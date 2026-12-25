//! The walk of a share: a few threads list the folders (`Crawl`), staying just ahead of the one
//! thread that writes the index in order (`build`).

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::UNIX_EPOCH;

use super::{Progress, Share, Totals, Writer};

/// Listings that wait to be written: with more, the threads that list wait for the writer (who
/// is much faster than the server, so this only bounds the memory when something is odd).
const MAX_WAITING: usize = 4096;
/// Files nobody looks for (lower case); Office's lock files (~$name) are left out too.
const SKIPPED_FILES: &[&str] = &["thumbs.db", "desktop.ini", ".ds_store"];
const SKIPPED_FOLDERS: &[&str] =
    &["$recycle.bin", "system volume information", ".trashes", ".temporaryitems", ".spotlight-v100", ".fseventsd"];

#[derive(Default)]
struct Listing {
    /// Name and modification time (ms since 1970), sorted by name.
    folders: Vec<(String, u64)>,
    /// Name, size and modification time (s since 1970), sorted by name.
    files: Vec<(String, u64, u64)>,
}

/// What a folder holds now. Links are left out (a link to a folder above would never end).
fn list(path: &Path) -> std::io::Result<Listing> {
    let mut listing = Listing::default();
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.contains(['\t', '\n', '\r']) {
            continue;
        }
        let (Ok(kind), Ok(meta)) = (entry.file_type(), entry.metadata()) else { continue };
        let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
        let lower = name.to_lowercase();
        if kind.is_symlink() {
            continue;
        } else if kind.is_dir() {
            if !SKIPPED_FOLDERS.contains(&lower.as_str()) {
                listing.folders.push((name, modified));
            }
        } else if !SKIPPED_FILES.contains(&lower.as_str()) && !name.starts_with("~$") {
            listing.files.push((name, meta.len(), modified / 1000));
        }
    }
    listing.folders.sort();
    listing.files.sort();
    Ok(listing)
}

/// A folder's place in the walk: which of its siblings it is (sorted by name), at each depth from
/// the share down. Compared, the keys give the order the folders are written in: a folder before
/// what is below it, and all of that before its next sibling.
type Key = Vec<u32>;

#[derive(Default)]
struct Queue {
    /// Folders to list, the one that is written first on top.
    pending: BinaryHeap<Reverse<(Key, PathBuf)>>,
    /// Listed, not written yet.
    listed: HashMap<Key, std::io::Result<Listing>>,
    /// The writer waits for a listing: the threads go on even with MAX_WAITING listings kept.
    wanted: bool,
    closed: bool,
}

/// Threads that list the folders of a share, each adding the subfolders it finds to the queue.
/// They take the folder that is written first, so they stay just ahead of the writer.
struct Crawl {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    threads: Vec<JoinHandle<()>>,
}

fn locked(queue: &(Mutex<Queue>, Condvar)) -> MutexGuard<'_, Queue> {
    queue.0.lock().unwrap_or_else(|e| e.into_inner())
}

impl Crawl {
    fn start(root: PathBuf, threads: usize) -> Self {
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        locked(&queue).pending.push(Reverse((Key::new(), root)));
        let threads = (0..threads.max(1))
            .map(|_| {
                let queue = queue.clone();
                std::thread::spawn(move || {
                    loop {
                        let (key, path) = {
                            let mut state = locked(&queue);
                            loop {
                                if state.closed {
                                    return;
                                }
                                if (state.listed.len() < MAX_WAITING || state.wanted)
                                    && let Some(Reverse(job)) = state.pending.pop()
                                {
                                    break job;
                                }
                                state = queue.1.wait(state).unwrap_or_else(|e| e.into_inner());
                            }
                        };
                        let listing = list(&path);
                        let mut state = locked(&queue);
                        for (i, (name, _)) in listing.iter().flat_map(|listing| listing.folders.iter().enumerate()) {
                            let mut child = key.clone();
                            child.push(i as u32);
                            state.pending.push(Reverse((child, path.join(name))));
                        }
                        state.listed.insert(key, listing);
                        drop(state);
                        queue.1.notify_all();
                    }
                })
            })
            .collect();
        Self { queue, threads }
    }

    /// The listing of the folder at `key`, once a thread has it. Asked for in the order the
    /// folders are written, each once.
    fn take(&self, key: &Key) -> std::io::Result<Listing> {
        let mut state = locked(&self.queue);
        loop {
            if let Some(listing) = state.listed.remove(key) {
                state.wanted = false;
                drop(state);
                self.queue.1.notify_all(); // there is room for another listing
                return listing;
            }
            if !state.wanted {
                state.wanted = true;
                self.queue.1.notify_all();
            }
            state = self.queue.1.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Drop for Crawl {
    fn drop(&mut self) {
        locked(&self.queue).closed = true;
        self.queue.1.notify_all();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// Walk `share` and write its index to `new`, with `threads` threads listing folders. Blocking,
/// for minutes on a big share; `progress.stop` ends it early.
pub fn build(share: &Share, new: &Path, threads: usize, progress: &Progress) -> Result<Totals, String> {
    let write = |e: std::io::Error| format!("cannot write the index of {} ({e})", share.name);
    let modified = std::fs::metadata(&share.root)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64);
    let mut out = Writer::create(new, &share.name).map_err(write)?;
    let crawl = Crawl::start(share.root.clone(), threads);
    // The folders still to write, the next one last: a folder, then what is below it.
    let mut ahead: Vec<(Key, String, u64)> = vec![(Key::new(), share.name.clone(), modified)];
    while let Some((key, name, modified)) = ahead.pop() {
        if progress.stop.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        let listing = match crawl.take(&key) {
            Ok(listing) => listing,
            Err(e) if key.is_empty() => return Err(format!("cannot list {} ({e})", share.root.display())),
            // The server is gone: give up, the index of the walk before stays.
            Err(e) if e.kind() != ErrorKind::PermissionDenied && std::fs::read_dir(&share.root).is_err() => {
                return Err(format!("the connection to {} was lost ({e})", share.root.display()));
            }
            // Only this folder cannot be read (not allowed, a name Windows cannot open): empty.
            Err(_) => Listing::default(),
        };
        out.folder(key.len() as u32, modified, &name).map_err(write)?;
        for (name, size, modified) in &listing.files {
            out.file(*size, *modified, name).map_err(write)?;
        }
        progress.entries.fetch_add(1 + listing.files.len() as u64, Ordering::Relaxed);
        for (i, (child, child_modified)) in listing.folders.into_iter().enumerate().rev() {
            let mut child_key = key.clone();
            child_key.push(i as u32);
            ahead.push((child_key, child, child_modified));
        }
    }
    drop(crawl);
    out.finish().map_err(write)
}
