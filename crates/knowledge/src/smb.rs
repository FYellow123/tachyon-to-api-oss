//! The company file server (\\fileserver): its folders and files found by name, and read as text.
//!
//! The server has no search of its own (no Windows Search index, 2026-11-10) and millions of
//! files, so the app keeps an index of the names (index.rs) on this computer and searches that;
//! what is inside the files is not searched. `read` goes to the server: a folder lists what is in
//! it now, a file is converted to text like an attachment. Everything happens with the user's own
//! account (shares.rs): there is no token and nothing to log in to.

mod index;
mod read;
mod refresh;
mod search;
mod shares;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::encode;
use index::{Progress, Totals};
pub use shares::Share;

/// The state of the indexes, next to them.
const KEPT_FILE: &str = "index.json";
const CHECK_TIMEOUT: Duration = Duration::from_secs(60);
/// Threads that list folders for one share's walk (index.rs). Measured on the real server
/// (2026-11-10): see knowledge.md.
const LISTING_THREADS: usize = 8;

/// LISTING_THREADS, or what TTA_SMB_THREADS says (for measuring).
fn listing_threads() -> usize {
    std::env::var("TTA_SMB_THREADS").ok().and_then(|n| n.parse().ok()).filter(|n| (1..=64).contains(n)).unwrap_or(LISTING_THREADS)
}

pub struct FileServer {
    /// Where the indexes are kept; None: nowhere, nothing is indexed.
    dir: Option<PathBuf>,
    state: Mutex<State>,
    /// Of the refresh running now.
    progress: Arc<Progress>,
    refreshing: AtomicBool,
    /// One check of the shares at a time.
    checking: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct State {
    server: String,
    /// The shares the last check could read; none when it could not reach the server.
    shares: Vec<Share>,
    kept: Kept,
}

impl State {
    /// What is kept is this server's (not one's the settings named before).
    fn kept_is_current(&self) -> bool {
        self.kept.server == self.server
    }

    /// The indexes of the shares that can be read now.
    fn indexed(&self) -> Vec<&Indexed> {
        match self.kept_is_current() {
            true => self.shares.iter().filter_map(|share| self.kept.shares.get(&share.name)).collect(),
            false => Vec::new(),
        }
    }
}

/// What is indexed (index.json).
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    server: String,
    shares: BTreeMap<String, Indexed>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Indexed {
    /// When its walk started, seconds since 1970.
    at: u64,
    folders: u64,
    files: u64,
}

/// For the window.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Overview {
    /// Shares the user can read now.
    pub shares: usize,
    /// Files in the indexes of those shares.
    pub files: u64,
    /// Folders and files in them: what a refresh will go through, about (`progress` of it).
    pub entries: u64,
    /// The oldest of their indexes (seconds since 1970); None: nothing is indexed yet.
    pub indexed_at: Option<u64>,
    pub indexing: bool,
    /// Folders and files the refresh running now has gone through.
    pub progress: u64,
}

#[derive(Debug, Default)]
pub struct Refreshed {
    pub totals: Totals,
    /// "share: why", for the shares whose index stays as it was.
    pub failed: Vec<String>,
    pub stopped: bool,
    pub seconds: u64,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn local(seconds: u64, format: &str) -> String {
    chrono::DateTime::from_timestamp(seconds as i64, 0).map(|t| t.with_timezone(&chrono::Local).format(format).to_string()).unwrap_or_default()
}

fn index_path(dir: &Path, share: &str) -> PathBuf {
    dir.join(format!("{}.idx", encode(share)))
}

/// Where a share's index is written until its walk is done.
fn new_path(dir: &Path, share: &str) -> PathBuf {
    dir.join(format!("{}.idx.new", encode(share)))
}

impl FileServer {
    pub fn new(dir: Option<PathBuf>) -> Arc<Self> {
        let kept = dir
            .as_ref()
            .and_then(|dir| std::fs::read(dir.join(KEPT_FILE)).ok())
            .and_then(|bytes| serde_json::from_slice::<Kept>(&bytes).ok())
            .unwrap_or_default();
        Arc::new(Self {
            dir,
            state: Mutex::new(State { kept, ..State::default() }),
            progress: Arc::new(Progress::default()),
            refreshing: AtomicBool::new(false),
            checking: tokio::sync::Mutex::new(()),
        })
    }

    #[cfg(test)]
    pub fn with_shares(dir: Option<PathBuf>, server: &str, shares: Vec<Share>) -> Arc<Self> {
        let files = Self::new(dir);
        {
            let mut state = files.state();
            state.server = server.into();
            state.shares = shares;
        }
        files
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ask `server` which shares the user can read now: how many, or why it cannot be reached.
    pub async fn check(&self, server: &str) -> Result<usize, crate::problem::Problem> {
        let _one = self.checking.lock().await;
        let name = server.to_string();
        let asked = tokio::time::timeout(CHECK_TIMEOUT, tokio::task::spawn_blocking(move || shares::readable(&name))).await;
        let found = match asked {
            Ok(Ok(found)) => found,
            Ok(Err(e)) => Err(crate::problem::Problem::new("smb.check_failed").because(e)),
            Err(_) => Err(crate::problem::Problem::new("smb.timeout").arg("server", server).arg("seconds", CHECK_TIMEOUT.as_secs())),
        };
        let mut state = self.state();
        state.server = server.to_string();
        match found {
            Ok(shares) => {
                state.shares = shares;
                Ok(state.shares.len())
            }
            Err(e) => {
                state.shares.clear();
                Err(e)
            }
        }
    }

    pub fn indexing(&self) -> bool {
        self.refreshing.load(Ordering::SeqCst)
    }

    pub fn overview(&self) -> Overview {
        let state = self.state();
        let indexed = state.indexed();
        Overview {
            shares: state.shares.len(),
            files: indexed.iter().map(|i| i.files).sum(),
            entries: indexed.iter().map(|i| i.files + i.folders).sum(),
            indexed_at: indexed.iter().map(|i| i.at).min(),
            indexing: self.indexing(),
            progress: self.progress.entries.load(Ordering::Relaxed),
        }
    }

    /// A share that can be read has no index, or one older than `age`.
    pub fn due(&self, age: Duration) -> bool {
        let state = self.state();
        // Every share has an index, and a fresh one.
        let fresh = state.indexed().into_iter().filter(|index| now().saturating_sub(index.at) < age.as_secs()).count();
        let all_fresh = fresh == state.shares.len();
        self.dir.is_some() && !state.shares.is_empty() && !all_fresh
    }

    /// End the refresh running now; what it has written so far is thrown away.
    pub fn stop(&self) {
        self.progress.stop.store(true, Ordering::Relaxed);
    }
}

/// The path ("share/folder/name"; empty: the server itself) an id of the file server stands for:
/// `smb:share/folder/name`, or the folder's or file's address on `server` as people write it
/// (`\\fileserver\share\…`, `//fileserver/share/…`, `smb://fileserver/share/…`). None: not one of these.
pub fn parse_id(id: &str, server: &str) -> Option<String> {
    let text = id.trim().replace('\\', "/");
    let lower = text.to_ascii_lowercase();
    let on_server = |rest: &str| {
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        shares::same_host(host, server).then(|| path.to_string())
    };
    let path = if lower.starts_with("smb://") {
        on_server(&text[6..])?
    } else if let Some(rest) = text.strip_prefix("//") {
        on_server(rest)?
    } else if lower.starts_with("smb:") {
        text[4..].to_string()
    } else {
        return None;
    };
    Some(path.split('/').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("/"))
}

#[cfg(test)]
mod tests;
