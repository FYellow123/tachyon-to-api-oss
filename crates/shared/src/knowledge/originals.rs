//! Deleting the files the MCP `read` tool handed over (crates/knowledge, originals.rs). Here for
//! the watchdog too, which works without the library.

use std::path::Path;
use std::time::{Duration, SystemTime};

/// Delete everything in `dir`, and `dir` when nothing is left in it. A file a program still
/// holds open stays (Windows), for the next time.
pub fn clear(dir: &Path) {
    sweep(dir, Duration::ZERO);
    let _ = std::fs::remove_dir(dir);
}

/// Each file has a folder of its own in `dir`: the ones whose file was written longer ago than
/// `kept_for` go.
pub fn sweep(dir: &Path, kept_for: Duration) {
    let Ok(folders) = std::fs::read_dir(dir) else { return };
    let now = SystemTime::now();
    for folder in folders.flatten() {
        let path = folder.path();
        let written = |path: &Path| std::fs::metadata(path).and_then(|meta| meta.modified()).ok();
        let files = std::fs::read_dir(&path).map(|files| files.flatten().filter_map(|file| written(&file.path())).max());
        // The newest file's time; an empty folder's own; what is no folder goes too.
        let newest = files.ok().flatten().or_else(|| written(&path));
        let old = newest.is_none_or(|at| now.duration_since(at).is_ok_and(|age| age >= kept_for));
        if old && std::fs::remove_dir_all(&path).is_err() {
            let _ = std::fs::remove_file(&path);
        }
    }
}
