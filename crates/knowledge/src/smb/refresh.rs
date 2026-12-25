//! Refreshing the index: every readable share walked side by side, each index written beside the
//! old one and put in its place when done, and index files of other shares cleared away.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{index, index_path, listing_threads, new_path, now, FileServer, Indexed, Kept, Refreshed, Share, KEPT_FILE};

/// Clears the flag when the refresh ends, however it ends.
struct Running<'a>(&'a AtomicBool);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl FileServer {
    /// Walk every share that can be read and write its index, the shares side by side. None:
    /// nothing to do (a refresh is running already, no share, nowhere to keep it).
    pub async fn refresh(&self) -> Option<Refreshed> {
        let dir = self.dir.clone()?;
        if self.refreshing.swap(true, Ordering::SeqCst) {
            return None;
        }
        let _running = Running(&self.refreshing);
        let (server, shares) = {
            let state = self.state();
            (state.server.clone(), state.shares.clone())
        };
        if shares.is_empty() {
            return None;
        }
        self.progress.entries.store(0, Ordering::Relaxed);
        self.progress.stop.store(false, Ordering::Relaxed);
        let started = Instant::now();
        let mut refreshed = Refreshed::default();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            refreshed.failed.push(format!("cannot create {} ({e})", dir.display()));
            return Some(refreshed);
        }
        {
            // Another server's names are no use here.
            let mut state = self.state();
            if state.kept.server != server {
                state.kept = Kept { server: server.clone(), shares: BTreeMap::new() };
                clear(&dir, &[]);
            }
        }
        let walks = shares.iter().cloned().map(|share| {
            let (current, new, progress, at) = (index_path(&dir, &share.name), new_path(&dir, &share.name), self.progress.clone(), now());
            tokio::task::spawn_blocking(move || {
                let built = index::build(&share, &new, listing_threads(), &progress)
                    .and_then(|built| replace(&new, &current).map(|()| built).map_err(|e| format!("cannot keep the index ({e})")));
                if built.is_err() {
                    let _ = std::fs::remove_file(&new);
                }
                (share.name, at, built)
            })
        });
        let walked = futures_util::future::join_all(walks).await;
        let mut state = self.state();
        for walk in walked {
            match walk {
                Ok((share, at, Ok(built))) => {
                    refreshed.totals.folders += built.folders;
                    refreshed.totals.files += built.files;
                    state.kept.shares.insert(share, Indexed { at, folders: built.folders, files: built.files });
                }
                Ok((share, _, Err(e))) => refreshed.failed.push(format!("{share}: {e}")),
                Err(e) => refreshed.failed.push(e.to_string()),
            }
        }
        // A share that is gone, or that the user may not read any more: its names are not kept.
        state.kept.shares.retain(|name, _| shares.iter().any(|share| share.name == *name));
        clear(&dir, &shares);
        match serde_json::to_vec_pretty(&state.kept) {
            Ok(json) => {
                if let Err(e) = std::fs::write(dir.join(KEPT_FILE), json) {
                    log::warn!("cannot write {} ({e})", dir.join(KEPT_FILE).display());
                }
            }
            Err(e) => log::warn!("cannot write the state of the file server's index ({e})"),
        }
        refreshed.stopped = self.progress.stop.load(Ordering::Relaxed);
        refreshed.seconds = started.elapsed().as_secs();
        Some(refreshed)
    }
}

/// Put the finished index in place of the one before. A search may be reading the old one: try
/// again a few times. Blocking.
fn replace(new: &Path, current: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::rename(new, current) {
            Ok(()) => return Ok(()),
            Err(e) if tries >= 10 => return Err(e),
            Err(_) => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    }
}

/// Delete the index files in `dir` that belong to none of `shares` (and the unfinished ones).
fn clear(dir: &Path, shares: &[Share]) {
    let kept: Vec<PathBuf> = shares.iter().map(|share| index_path(dir, &share.name)).collect();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if (name.ends_with(".idx") || name.ends_with(".idx.new")) && !kept.contains(&path) {
            let _ = std::fs::remove_file(&path);
        }
    }
}
