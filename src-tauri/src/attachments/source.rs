//! Getting a file's bytes: image/PDF blocks from the client (base64 or a URL to download) and
//! local paths, checked against the formats and sizes Tachyon accepts.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use base64::Engine;
use regex::Regex;
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use super::{
    block_extension, mime_for_extension, sha256_hex, Loaded, Source, EXTENSIONS, IMAGE_TYPES, MAX_FILE_BYTES,
    MAX_IMAGE_BYTES,
};
use crate::net::ThroughProxy;
use crate::tachyon::error_chain;

const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60);

/// An image/document content block with base64 data or a URL, or None if it can't be attached.
pub fn source_from_block(block: &Value) -> Option<Source> {
    let src = &block["source"];
    let kind = if block["type"] == "image" { "image" } else { "document" };
    let title = block["title"].as_str().filter(|t| !t.is_empty());
    if src["type"] == "url"
        && let Some(url) = src["url"].as_str().filter(|u| u.starts_with("http://") || u.starts_with("https://"))
    {
        let name = title.map(str::to_string).unwrap_or_else(|| url_file_name(url));
        let name = if name.is_empty() { format!("{kind}-url") } else { name };
        return Some(Source::Url { name: safe_name(&name), url: url.into() });
    }
    let mime = src["media_type"].as_str().unwrap_or_default().to_lowercase();
    let ext = block_extension(&mime)?;
    if src["type"] != "base64" {
        return None;
    }
    let data = decode_base64(src["data"].as_str().unwrap_or_default())?;
    let name = match title {
        Some(title) => title.to_string(),
        None => format!("{kind}-{}.{ext}", &sha256_hex(&[&data])[..8]),
    };
    Some(Source::Inline { name: safe_name(&name), mime, data: data.into() })
}

/// The last path segment of a URL, percent-decoded.
fn url_file_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let path = path.splitn(4, '/').nth(3).unwrap_or_default(); // after scheme://host/
    let last = path.rsplit('/').next().unwrap_or_default();
    percent_encoding::percent_decode_str(last).decode_utf8_lossy().into_owned()
}

/// Lenient like Python's b64decode(validate=False): characters outside the alphabet are skipped.
fn decode_base64(data: &str) -> Option<Vec<u8>> {
    let config = base64::engine::GeneralPurposeConfig::new()
        .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true);
    let engine = base64::engine::GeneralPurpose::new(&base64::alphabet::STANDARD, config);
    // As it is, mostly: a copy without the other characters (megabytes, for an image) only if needed.
    engine.decode(data).ok().or_else(|| {
        let cleaned: String = data.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=')).collect();
        engine.decode(cleaned).ok()
    })
}

/// `~`, environment variables, and a relative path against the client's working directory.
pub fn resolve_path(raw: &str, cwd: Option<&str>) -> Result<PathBuf, String> {
    let trimmed = raw.trim().trim_matches('"');
    let path = PathBuf::from(expand_vars(&expand_user(trimmed)));
    if path.is_absolute() {
        return Ok(path);
    }
    match cwd {
        Some(cwd) => Ok(Path::new(cwd).join(path)),
        None => Err(format!("relative path '{raw}' given and the working directory is unknown")),
    }
}

fn expand_user(path: &str) -> String {
    let rest = match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => rest,
        _ => return path.to_string(),
    };
    match std::env::home_dir() {
        Some(home) => format!("{}{rest}", home.display()),
        None => path.to_string(),
    }
}

/// $NAME, ${NAME} and (on Windows) %NAME%; unknown variables stay as they are.
fn expand_vars(path: &str) -> String {
    static VAR: LazyLock<Regex> = LazyLock::new(|| {
        let percent = if cfg!(windows) { r"|%([A-Za-z_][A-Za-z0-9_()]*)%" } else { "" };
        Regex::new(&format!(r"\$([A-Za-z_][A-Za-z0-9_]*)|\$\{{([^}}]+)\}}{percent}")).expect("valid regex")
    });
    VAR.replace_all(path, |caps: &regex::Captures| {
        let name = (1..=3).find_map(|i| caps.get(i)).expect("one group matches").as_str();
        std::env::var(name).unwrap_or_else(|_| caps[0].to_string())
    })
    .into_owned()
}

/// The file's content: read from disk, downloaded, or as the client sent it; of a type and a
/// size Tachyon accepts.
pub(super) async fn load(source: &Source, cwd: Option<&str>, http: &reqwest::Client) -> Result<Loaded, String> {
    let file = match source {
        Source::Inline { name, mime, data } => Loaded { name: name.clone(), mime: mime.clone(), data: data.clone() },
        Source::Path(raw) => read_file(raw, cwd).await?,
        Source::Url { name, url } => download(name, url, http).await?,
    };
    let limit = size_limit(&file.mime);
    if file.data.len() > limit {
        return Err(too_large(&file.name, limit));
    }
    Ok(file)
}

async fn read_file(raw: &str, cwd: Option<&str>) -> Result<Loaded, String> {
    let path = resolve_path(raw, cwd)?;
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let Some(mime) = mime_for_extension(&ext) else {
        let formats: Vec<&str> = EXTENSIONS.iter().map(|(e, _)| *e).collect();
        return Err(format!("unsupported file type .{ext} (supported: {})", formats.join(", ")));
    };
    let name = safe_name(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    let meta = tokio::fs::metadata(&path).await.ok().filter(|m| m.is_file());
    let Some(meta) = meta else { return Err(format!("file not found: {}", path.display())) };
    let limit = size_limit(mime);
    if meta.len() as usize > limit {
        return Err(too_large(&name, limit)); // before it is read
    }
    let data = tokio::fs::read(&path).await.map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Ok(Loaded { name, mime: mime.into(), data: data.into() })
}

fn size_limit(mime: &str) -> usize {
    if IMAGE_TYPES.contains(&mime) { MAX_IMAGE_BYTES } else { MAX_FILE_BYTES }
}

fn too_large(name: &str, limit: usize) -> String {
    format!("{name} is larger than Tachyon's limit of {} MB", limit / (1024 * 1024))
}

/// Fetch an image/PDF given by URL (the API's {"type": "url"} sources); Tachyon only takes
/// uploaded files.
async fn download(name: &str, url: &str, http: &reqwest::Client) -> Result<Loaded, String> {
    let failed = |e: reqwest::Error| format!("download of {url} failed: {}", error_chain(&e));
    let mut response = http.get(url).timeout(DOWNLOAD_TIMEOUT).send_through_proxy().await.map_err(failed)?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(format!("download of {url} failed: HTTP {status}"));
    }
    let header = response.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok());
    let mut mime = header.unwrap_or_default().split(';').next().unwrap_or_default().trim().to_lowercase();
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        data.extend_from_slice(&chunk);
        if data.len() > MAX_FILE_BYTES {
            return Err(format!("{url} is larger than {} MB", MAX_FILE_BYTES / (1024 * 1024)));
        }
    }
    if block_extension(&mime).is_none() {
        // Servers often send application/octet-stream.
        let ext = name.rsplit('.').next().unwrap_or_default().to_lowercase();
        if let Some(by_name) = mime_for_extension(&ext) {
            mime = by_name.into();
        }
    }
    let Some(ext) = block_extension(&mime) else {
        let what = if mime.is_empty() { "unknown type" } else { &mime };
        return Err(format!("{url} is not a PNG/JPEG/GIF/WebP image or PDF ({what})"));
    };
    let name = if name.contains('.') { name.to_string() } else { format!("{name}.{ext}") };
    Ok(Loaded { name, mime, data: data.into() })
}

/// NFC, without control/format characters, at most 255 characters; "file" if nothing is left.
fn safe_name(name: &str) -> String {
    let cleaned: String = name.nfc().filter(|&c| !is_other_category(c)).collect();
    let cleaned: String = cleaned.trim().chars().take(255).collect();
    if cleaned.is_empty() { "file".into() } else { cleaned }
}

/// Unicode category C (control, format, private use) as far as it matters for file names.
fn is_other_category(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{00AD}' | '\u{0600}'..='\u{0605}' | '\u{061C}' | '\u{06DD}' | '\u{070F}' | '\u{180E}'
            | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}' | '\u{E000}'..='\u{F8FF}'
            | '\u{E0001}' | '\u{E0020}'..='\u{E007F}' | '\u{F0000}'..='\u{10FFFF}')
}

#[cfg(test)]
mod tests;
