//! The lists of chats to delete should the app be killed before it deletes them itself. Each
//! kind of chat the app keeps on Tachyon (made ahead, holding attachments, kept for a
//! conversation) lists its tabs in a file of its own, for the watchdog or the next start.

use std::path::{Path, PathBuf};

use super::TachyonClient;

/// A file that lists chats by their tab ids (a JSON array). There is no file while there are
/// none, and no list at all without a path (tests).
#[derive(Debug, Clone)]
pub struct TabList {
    path: Option<PathBuf>,
    /// The chats it lists, as the log calls them.
    chats: &'static str,
}

impl TabList {
    pub const POOLED: &'static str = "pre-created Tachyon chat(s)";
    pub const HOLDERS: &'static str = "Tachyon chat(s) that held attachments";
    pub const KEPT: &'static str = "Tachyon chat(s) kept for conversations";

    pub fn new(path: Option<PathBuf>, chats: &'static str) -> Self {
        Self { path, chats }
    }

    pub fn read(&self) -> Vec<String> {
        self.path.as_deref().map(read_tab_ids).unwrap_or_default()
    }

    /// The list is `tabs` from now on. To be called where the tabs change, under their lock:
    /// of two changes, the later one's list is the one that stays.
    pub fn write<'a>(&self, tabs: impl IntoIterator<Item = &'a String>) {
        let Some(path) = &self.path else { return };
        let tabs: Vec<&String> = tabs.into_iter().collect();
        let result = if tabs.is_empty() {
            match std::fs::remove_file(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            }
        } else {
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(path, serde_json::to_string(&tabs).expect("tab ids serialize")))
        };
        if let Err(e) = result {
            log::warn!("could not save the list of {} to {}: {e}", self.chats, path.display());
        }
    }

    /// Delete the chats the file lists from a run that was killed: all but this run's own,
    /// which `mine` gives. Returns how many; the file is the caller's to write afterwards.
    pub async fn delete_leftovers(&self, tachyon: &TachyonClient, mine: impl FnOnce() -> Vec<String>) -> usize {
        let listed = self.read();
        // Asked after the file was read: a chat this run lists meanwhile is among its own.
        let mine = mine();
        let left: Vec<String> = listed.into_iter().filter(|tab| !mine.contains(tab)).collect();
        for tab_id in &left {
            tachyon.delete_tab(tab_id).await;
        }
        if !left.is_empty() {
            log::info!("deleted {} leftover {}", left.len(), self.chats);
        }
        left.len()
    }

    /// Delete every chat the file lists, and the file: the app that listed them is gone (the
    /// watchdog).
    pub async fn delete_all(&self, tachyon: &TachyonClient) {
        self.delete_leftovers(tachyon, Vec::new).await;
        self.write(std::iter::empty());
    }
}

/// The tab ids a list file holds (none if there is no file).
pub(crate) fn read_tab_ids(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}
