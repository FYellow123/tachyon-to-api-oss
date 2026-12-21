//! Claude Code's native CLI, installed the way Anthropic's install.ps1 / install.sh do it: the
//! latest version's binary from downloads.claude.ai, checked against the release manifest's
//! SHA-256, then `claude install` puts it in place (~/.local/bin, ~/.local/share/claude); it does
//! not put ~/.local/bin on PATH (it only says how), so path.rs does. The compressed binary (manifest.zst.json, a third of the size) is tried first, as
//! install.sh does when zstd is around.
//!
//! Uninstalling is what Anthropic's docs say: delete ~/.local/bin/claude and ~/.local/share/claude.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::download::{self, hex, is_sha256};
use super::{run, Places, Report};
use crate::problem::Problem;

const RELEASES: &str = "https://downloads.claude.ai/claude-code-releases";
/// `claude install` copies the binary and sets up PATH: seconds, normally.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);
/// What `claude install` is told: the release channel its auto-updates follow (as install.ps1).
const CHANNEL: &str = "latest";

/// Claude Code's name for this system ("win32-x64", "darwin-arm64", ...).
pub(super) fn platform() -> Option<&'static str> {
    let arm = super::on_arm();
    match std::env::consts::OS {
        "windows" => Some(if arm { "win32-arm64" } else { "win32-x64" }),
        "macos" => Some(if arm { "darwin-arm64" } else { "darwin-x64" }),
        _ => None,
    }
}

#[derive(Debug, Deserialize)]
struct Manifest {
    platforms: HashMap<String, Binary>,
}

#[derive(Debug, Clone, Deserialize)]
struct Binary {
    binary: String,
    checksum: String,
    size: Option<u64>,
}

impl Manifest {
    fn binary(&self, platform: &str, file: &str) -> Result<Binary, Problem> {
        let entry = || Problem::new("claude.manifest_entry").arg("file", file).arg("platform", platform);
        let binary = self.platforms.get(platform).ok_or_else(entry)?;
        if !is_sha256(&binary.checksum) || binary.binary.contains(['/', '\\']) {
            return Err(entry());
        }
        Ok(binary.clone())
    }
}

fn manifest(text: &str, file: &str) -> Result<Manifest, Problem> {
    serde_json::from_str(text).map_err(|e| Problem::new("file.parse").arg("path", file).because(e))
}

/// "2.1.318" (an HTML error page is not a version).
fn valid_version(text: &str) -> Option<String> {
    let version = text.trim();
    let re = regex::Regex::new(r"^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$").ok()?;
    re.is_match(version).then(|| version.to_string())
}

pub(super) async fn install(http: &reqwest::Client, work: &Path, report: &dyn Report) -> Result<String, Problem> {
    let platform = platform().ok_or_else(|| Problem::new("claude.no_build"))?;
    let latest = download::text(http, &format!("{RELEASES}/latest")).await?;
    let version = valid_version(&latest).ok_or_else(|| {
        Problem::new("claude.no_version").because(format!("{:?}", latest.chars().take(60).collect::<String>()))
    })?;
    log::info!("installing Claude Code {version} ({platform})");
    let base = format!("{RELEASES}/{version}");
    let binary = manifest(&download::text(http, &format!("{base}/manifest.json")).await?, "manifest.json")?
        .binary(platform, "manifest.json")?;
    let dest = work.join(format!("claude-{version}-{platform}{}", std::env::consts::EXE_SUFFIX));
    if let Err(e) = compressed(http, &base, platform, &binary, &dest, report).await {
        log::warn!("the compressed Claude Code download did not work ({e}); downloading it uncompressed");
        let response = download::get(http, &format!("{base}/{platform}/{}", binary.binary)).await?;
        let saved = download::save(response, &dest, binary.size, report).await?;
        check(&saved.sha256, &binary.checksum, &binary.binary)?;
    }
    executable(&dest)?;
    report.installing();
    let mut command = Command::new(&dest);
    command.args(["install", CHANNEL]);
    // It asks downloads.claude.ai for the channel's version, and finds a proxy in its
    // environment only: without one there, it is told the one the system finds.
    if let Some(proxy) = reqwest::Url::parse(RELEASES).ok().and_then(|url| crate::net::proxy(&url)) {
        let proxy = proxy.as_str().trim_end_matches('/');
        command.env("HTTPS_PROXY", proxy).env("HTTP_PROXY", proxy);
    }
    let output = run(command, INSTALL_TIMEOUT).await?;
    log::info!("claude install: {}", super::last_lines(&output, 8));
    if let Some(home) = std::env::home_dir() {
        let bin = home.join(".local").join("bin");
        if let Err(e) = super::path::ensure(&bin) {
            log::warn!("cannot put {} on PATH: {e}", bin.display());
        }
    }
    Ok(version)
}

/// The zstd-compressed binary, unpacked to `dest` and checked against both manifests.
async fn compressed(
    http: &reqwest::Client,
    base: &str,
    platform: &str,
    plain: &Binary,
    dest: &Path,
    report: &dyn Report,
) -> Result<(), Problem> {
    let size = plain.size.ok_or_else(|| Problem::new("claude.no_size"))?;
    let packed = manifest(&download::text(http, &format!("{base}/manifest.zst.json")).await?, "manifest.zst.json")?
        .binary(platform, "manifest.zst.json")?;
    let zst = PathBuf::from(format!("{}.zst", dest.display()));
    let response = download::get(http, &format!("{base}/{platform}/{}", packed.binary)).await?;
    let saved = download::save(response, &zst, packed.size, report).await?;
    check(&saved.sha256, &packed.checksum, &packed.binary)?;
    let (from, to) = (zst.clone(), dest.to_path_buf());
    let unpacked = tokio::task::spawn_blocking(move || unzstd(&from, &to, size)).await.map_err(Problem::error)?;
    let _ = std::fs::remove_file(&zst);
    check(&unpacked?, &plain.checksum, &plain.binary)
}

/// Unpack `src` into `dest`, its first `size` bytes (as install.sh: `head -c size`); returns
/// their SHA-256.
fn unzstd(src: &Path, dest: &Path, size: u64) -> Result<String, Problem> {
    let unpack = |e: std::io::Error| Problem::new("claude.unpack").arg("path", src.display()).because(e);
    let input = std::fs::File::open(src).map_err(|e| Problem::new("file.read").arg("path", src.display()).because(e))?;
    let mut decoder = zstd::stream::read::Decoder::new(input).map_err(unpack)?;
    // A large binary may be packed with a long window (zstd --long).
    decoder.window_log_max(31).map_err(unpack)?;
    let mut limited = decoder.take(size);
    let mut out = std::fs::File::create(dest).map_err(|e| Problem::new("file.create").arg("path", dest.display()).because(e))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let n = limited.read(&mut buffer).map_err(unpack)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        out.write_all(&buffer[..n]).map_err(|e| Problem::new("file.write").arg("path", dest.display()).because(e))?;
        total += n as u64;
    }
    if total != size {
        return Err(Problem::new("claude.unpacked_size").arg("path", src.display()).arg("bytes", total).arg("size", size));
    }
    Ok(hex(&hasher.finalize()))
}

fn check(actual: &str, expected: &str, file: &str) -> Result<(), Problem> {
    if actual.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err(Problem::new("claude.checksum").arg("file", file).because(format!("SHA-256 {actual}, {expected} expected")))
    }
}

#[cfg(unix)]
fn executable(path: &Path) -> Result<(), Problem> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).map_err(|e| Problem::new("claude.executable").arg("path", path.display()).because(e))
}

#[cfg(not(unix))]
fn executable(_path: &Path) -> Result<(), Problem> {
    Ok(())
}

/// Windows refuses to delete a program that is running.
fn in_use(error: &std::io::Error) -> bool {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    cfg!(windows) && matches!(error.raw_os_error(), Some(ACCESS_DENIED | SHARING_VIOLATION))
}

/// Delete the native install. The launcher goes first: while Claude Code runs it cannot be
/// deleted (Windows), and then nothing has changed yet.
pub(super) fn uninstall(places: &Places) -> Result<(), Problem> {
    let launcher = places.claude_launcher();
    delete(&launcher, |path| std::fs::remove_file(path))?;
    // Launchers an update set aside (claude.exe.old.<time>).
    if let (Some(bin), Some(name)) = (launcher.parent(), launcher.file_name()) {
        let old = format!("{}.old.", name.to_string_lossy());
        for entry in std::fs::read_dir(bin).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(&old) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    delete(&places.claude_share(), |path| std::fs::remove_dir_all(path))
}

/// Delete a part of the install; one that is not there is fine, one that Claude Code is
/// running cannot go (Windows).
fn delete(path: &Path, remove: impl FnOnce(&Path) -> std::io::Result<()>) -> Result<(), Problem> {
    match remove(path) {
        Ok(()) => log::info!("deleted {}", path.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) if in_use(&e) => return Err(Problem::new("claude.running")),
        Err(e) => return Err(Problem::new("file.delete").arg("path", path.display()).because(e)),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clients::detect::detect_with;
    use crate::routing::Client;

    #[test]
    fn versions_and_manifests() {
        assert_eq!(valid_version("2.1.318\n").as_deref(), Some("2.1.318"));
        assert_eq!(valid_version("2.2.0-beta.1").as_deref(), Some("2.2.0-beta.1"));
        assert_eq!(valid_version("<!doctype html>"), None);
        let text = format!(r#"{{"version": "2.1.318", "platforms": {{"win32-x64": {{"binary": "claude.exe", "checksum": "{}", "size": 3}}}}}}"#, "a".repeat(64));
        let m = manifest(&text, "manifest.json").unwrap();
        assert_eq!(m.binary("win32-x64", "manifest.json").unwrap().size, Some(3));
        assert!(m.binary("darwin-arm64", "manifest.json").unwrap_err().to_string().contains("darwin-arm64"));
        let bad = text.replace("claude.exe", "../claude.exe");
        assert!(manifest(&bad, "m").unwrap().binary("win32-x64", "m").is_err());
        assert!(check("ABC", "abc", "f").is_ok() && check("abd", "abc", "f").is_err());
    }

    #[test]
    fn unpacks_the_compressed_binary_up_to_its_size() {
        let dir = std::env::temp_dir().join(format!("tta-zstd-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        // install.sh keeps the first `size` bytes of what the archive unpacks to.
        let data = b"claude binary + trailing bundle";
        std::fs::write(dir.join("c.zst"), zstd::encode_all(&data[..], 3).unwrap()).unwrap();
        let sha = unzstd(&dir.join("c.zst"), &dir.join("c"), 13).unwrap();
        assert_eq!(std::fs::read(dir.join("c")).unwrap(), b"claude binary");
        assert_eq!(sha, hex(&Sha256::digest(b"claude binary")));
        assert!(unzstd(&dir.join("c.zst"), &dir.join("d"), 999).unwrap_err().to_string().contains("999 expected"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn uninstall_deletes_the_launcher_and_versions_only() {
        let root = std::env::temp_dir().join(format!("tta-claude-{}", uuid::Uuid::new_v4()));
        let places = Places::under(&root);
        let launcher = places.claude_launcher();
        std::fs::create_dir_all(launcher.parent().unwrap()).unwrap();
        std::fs::write(&launcher, "").unwrap();
        std::fs::write(launcher.with_file_name(format!("{}.old.123", launcher.file_name().unwrap().to_string_lossy())), "").unwrap();
        std::fs::write(launcher.with_file_name("other-tool"), "").unwrap();
        std::fs::create_dir_all(places.claude_share().join("versions")).unwrap();
        std::fs::write(places.claude_share().join("versions").join("2.1.318"), "").unwrap();
        std::fs::create_dir_all(&places.claude_dir).unwrap();
        assert_eq!(detect_with(Client::ClaudeCode, &places, &[]).len(), 1);
        uninstall(&places).unwrap();
        assert!(detect_with(Client::ClaudeCode, &places, &[]).is_empty());
        let left: Vec<String> = std::fs::read_dir(launcher.parent().unwrap()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into()).collect();
        assert_eq!(left, ["other-tool"]);
        assert!(!places.claude_share().exists() && places.claude_dir.exists()); // the config stays
        uninstall(&places).unwrap(); // nothing left to do
        std::fs::remove_dir_all(&root).unwrap();
    }
}
