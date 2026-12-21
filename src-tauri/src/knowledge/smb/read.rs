//! Reading the file server: a folder's entries as they are now, or a file converted to text.

use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use super::index::fold;
use super::{local, FileServer};
use crate::knowledge::extract::{convert, MAX_DOWNLOAD};
use crate::knowledge::read::size_text;

const READ_TIMEOUT: Duration = Duration::from_secs(120);

/// Entries listed for a folder.
const MAX_LISTED: usize = 1000;

impl FileServer {
    /// The folder or file at `path` ("share/folder/name", from parse_id; empty: the shares): a
    /// folder's listing, or a file's text. The bool: the text may be kept for reading on (a
    /// file's; a listing is always asked for anew).
    pub async fn read(&self, path: &str) -> Result<(String, bool), String> {
        let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
        if parts.iter().any(|part| *part == "." || *part == ".." || part.contains(':')) {
            return Err(format!("{path:?} is not a path on the file server"));
        }
        let (server, shares) = {
            let state = self.state();
            (state.server.clone(), state.shares.clone())
        };
        if shares.is_empty() {
            return Err("the file server cannot be reached now (it answers inside the company network only)".into());
        }
        let Some((&first, below)) = parts.split_first() else {
            let mut text = format!("# \\\\{server} — {} share(s)\n\n", shares.len());
            shares.iter().for_each(|share| text.push_str(&format!("- [folder] smb:{}\n", share.name)));
            return Ok((text, false));
        };
        let Some(share) = shares.iter().find(|share| fold(&share.name) == fold(first)) else {
            let names: Vec<&str> = shares.iter().map(|share| share.name.as_str()).collect();
            return Err(format!(r"\\{server} has no share {first:?} this account can read: there are {}", names.join(", ")));
        };
        let full = below.iter().fold(share.root.clone(), |full, part| full.join(part));
        let id = std::iter::once(share.name.as_str()).chain(below.iter().copied()).collect::<Vec<_>>().join("/");
        let shown = format!(r"\\{server}\{}", id.replace('/', r"\"));
        let (label, name) = (shown.clone(), below.last().unwrap_or(&first).to_string());
        let work = tokio::task::spawn_blocking(move || fetch(&full, &id, &label));
        let fetched = match tokio::time::timeout(READ_TIMEOUT, work).await {
            Ok(Ok(fetched)) => fetched?,
            Ok(Err(e)) => return Err(format!("reading {shown} failed ({e})")),
            Err(_) => return Err(format!("{shown} did not come within {} s", READ_TIMEOUT.as_secs())),
        };
        match fetched {
            Fetched::Folder(text) => Ok((text, false)),
            Fetched::File { bytes, size, modified } => {
                let text = convert(name.clone(), None, bytes).await?;
                Ok((format!("# {name}\nPath: {shown}{} · modified {}\n\n{text}", size_text(size), local(modified, "%Y-%m-%d")), true))
            }
        }
    }
}

enum Fetched {
    Folder(String),
    File { bytes: Vec<u8>, size: u64, modified: u64 },
}

/// What is at `full` now: a folder's entries (ids from `id` down), or a file's bytes. Blocking.
fn fetch(full: &Path, id: &str, shown: &str) -> Result<Fetched, String> {
    let seconds = |meta: &std::fs::Metadata| meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    let meta = std::fs::metadata(full).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("{shown} was not found (the name may have changed: read the folder above it)"),
        _ => format!("cannot read {shown} ({e})"),
    })?;
    if !meta.is_dir() {
        if meta.len() > MAX_DOWNLOAD as u64 {
            return Err(format!("{shown} is too big to read ({} MB)", meta.len() / 1_048_576));
        }
        let bytes = std::fs::read(full).map_err(|e| format!("cannot read {shown} ({e})"))?;
        return Ok(Fetched::File { bytes, size: meta.len(), modified: seconds(&meta) });
    }
    let (mut folders, mut files) = (Vec::new(), Vec::new());
    for entry in std::fs::read_dir(full).map_err(|e| format!("cannot list {shown} ({e})"))?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        match entry.metadata() {
            Ok(meta) if meta.is_dir() => folders.push(name),
            Ok(meta) => files.push((name, meta.len(), seconds(&meta))),
            Err(_) => {}
        }
    }
    folders.sort();
    files.sort();
    let mut text = format!("# {shown} — {} folder(s), {} file(s)\n\n", folders.len(), files.len());
    let lines = folders
        .iter()
        .map(|name| format!("- [folder] smb:{id}/{name}\n"))
        .chain(files.iter().map(|(name, size, modified)| format!("- smb:{id}/{name}{} · {}\n", size_text(*size), local(*modified, "%Y-%m-%d"))));
    lines.take(MAX_LISTED).for_each(|line| text.push_str(&line));
    if folders.len() + files.len() > MAX_LISTED {
        text.push_str(&format!("\n(Only the first {MAX_LISTED} are listed: search for a name in this folder to find the others.)\n"));
    }
    Ok(Fetched::Folder(text))
}
