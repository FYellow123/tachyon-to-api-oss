//! Session reuse: a client conversation keeps its Tachyon chat from turn to turn, and each turn
//! sends only what is new.
//!
//! Tachyon's models cache a chat's earlier messages, and what is read from the cache costs about
//! a tenth (references/tachyon-api.md): a chat that is continued within the cache's lifetime pays
//! full price for the new part only, while a new chat with the whole history flattened into one
//! message pays it for everything, every time.
//!
//! A chat is kept under the fingerprint (digest.rs) of the conversation it holds. A request whose
//! history up to one of its last replies has that fingerprint continues the chat with the
//! messages after that reply; any other request (a new conversation, one the client compacted or
//! edited, another model or system prompt) starts a new chat with the whole prompt, as before.
//! A chat also remembers the fingerprint before its last turn: a request that has that one (the
//! client did not get the reply, or dropped it: a retry, Esc) takes the turn back out of the chat
//! first.
//!
//! A `Lease` is a request's hold on its chat: it settles when the request ends, however it ends.

mod digest;
mod lease;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::tachyon::{TabList, TachyonClient};

pub(super) use digest::Digest;
pub(super) use lease::{note_payload, Lease};

/// A kept chat nobody continued for this long is deleted. The cache holds a conversation for
/// 5 minutes after its last use (measured 2026-11-14: read after 286 s, gone after 317 s; a read
/// starts the time anew); past that, continuing costs what a new chat costs.
const IDLE: Duration = Duration::from_secs(360);
/// The most chats kept at a time (the least recently used goes).
const MAX_KEPT: usize = 24;
/// How long a turn waits for a chat's last reply to end before it can be taken back: Tachyon
/// refuses to delete a message it is still generating, and nothing stops the generating.
const SETTLE: Duration = Duration::from_secs(30);
/// A head sent on its own is surely still cached this long after (see IDLE).
const HEAD_WARM: Duration = Duration::from_secs(270);
const HEADS_REMEMBERED: usize = 64;

/// A Tachyon chat kept between the turns of the conversation it holds.
struct Kept {
    /// The client it was made with deletes it.
    tachyon: TachyonClient,
    tab_id: String,
    session_id: String,
    /// The fingerprint of the conversation it holds, the reply of its last turn included.
    /// None: that turn did not end the way the client saw it; only `undo` leads back.
    key: Option<String>,
    undo: Option<Undo>,
    /// What its messages and replies add up to; past the model's capacity Tachyon would drop
    /// the first turns and cut the others short without a word.
    bytes: usize,
    used: Instant,
    /// The files attached in it.
    files: HashSet<String>,
    /// The toolNamespaces of its last message: its next ones have them too (plan.rs).
    namespaces: Option<Value>,
    /// The first chat to reference an uploaded file keeps the file alive: the attachment store
    /// deletes it when the app quits, nothing here does.
    holder: bool,
    /// [tachyon] delete_sessions.
    delete: bool,
    /// Its last reply went on after its tool calls; the client did not get that part.
    dropped: bool,
}

/// The chat as it was before its last turn, and how to get it back there.
#[derive(Clone)]
struct Undo {
    key: String,
    /// The messages (each with its reply) the turn added.
    exchanges: usize,
    bytes: usize,
    dropped: bool,
}

type HeadSlot = Arc<tokio::sync::Mutex<Option<Instant>>>;

/// The kept chats.
pub struct Sessions {
    kept: Mutex<Vec<Kept>>,
    /// The tabs of the chats kept or in a turn, listed in a file so that a killed app's can be
    /// deleted (by the watchdog, or the next start).
    tabs: Mutex<BTreeSet<String>>,
    list: TabList,
    /// Raised by clear(): a turn that started before it does not keep its chat.
    generation: AtomicU64,
    /// When each head was last sent on its own, locked while one is being sent for the first
    /// time in a while (see head_turn).
    heads: Mutex<HashMap<String, HeadSlot>>,
}

impl Sessions {
    pub fn new(file: Option<PathBuf>) -> Arc<Self> {
        Arc::new(Sessions {
            kept: Mutex::new(Vec::new()),
            tabs: Mutex::new(BTreeSet::new()),
            list: TabList::new(file, TabList::KEPT),
            generation: AtomicU64::new(0),
            heads: Mutex::new(HashMap::new()),
        })
    }

    fn kept(&self) -> MutexGuard<'_, Vec<Kept>> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// How many chats are kept now.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.kept().len()
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Take the chat that holds the conversation with one of these fingerprints (the first of
    /// them that leads to one): the chat, which fingerprint, and whether it is the one before the
    /// chat's last turn.
    fn take(&self, keys: &[String]) -> Option<(Kept, usize, bool)> {
        self.sweep();
        let mut kept = self.kept();
        for (n, key) in keys.iter().enumerate() {
            if let Some(i) = kept.iter().position(|chat| chat.key.as_ref() == Some(key)) {
                return Some((kept.remove(i), n, false));
            }
            if let Some(i) = kept.iter().position(|chat| chat.undo.as_ref().is_some_and(|undo| &undo.key == key)) {
                return Some((kept.remove(i), n, true));
            }
        }
        None
    }

    fn keep(&self, chat: Kept) {
        let mut gone = Vec::new();
        {
            let mut kept = self.kept();
            // One chat per fingerprint: the newer one is right about what the client has.
            if let Some(key) = &chat.key {
                let mut i = 0;
                while i < kept.len() {
                    if kept[i].key.as_ref() == Some(key) {
                        gone.push(kept.remove(i));
                        continue;
                    }
                    if kept[i].undo.as_ref().is_some_and(|undo| &undo.key == key) {
                        kept[i].undo = None;
                    }
                    i += 1;
                }
            }
            kept.push(chat);
            while kept.len() > MAX_KEPT {
                let oldest = (0..kept.len()).min_by_key(|&i| kept[i].used).expect("not empty");
                gone.push(kept.remove(oldest));
            }
        }
        gone.into_iter().for_each(|chat| self.discard(chat));
    }

    /// The chat is of no more use: delete it (unless it holds an attachment).
    fn discard(&self, mut chat: Kept) {
        self.untrack(&chat.tab_id);
        if chat.delete && !chat.holder {
            chat.tachyon.delete_tab_later(std::mem::take(&mut chat.tab_id));
        }
    }

    /// Delete the chats nobody continued in time.
    pub fn sweep(&self) {
        let expired: Vec<Kept> = {
            let mut kept = self.kept();
            let (expired, rest) = std::mem::take(&mut *kept).into_iter().partition(|chat| chat.used.elapsed() >= IDLE);
            *kept = rest;
            expired
        };
        if !expired.is_empty() {
            log::info!("deleting {} Tachyon chat(s) kept for conversations that did not go on", expired.len());
        }
        expired.into_iter().for_each(|chat| self.discard(chat));
    }

    /// Delete every kept chat (the app quits, the user logs out, the Tachyon connection or the
    /// setting changes); the chats of turns in progress go when their turns end. Returns how many.
    pub fn clear(&self) -> usize {
        self.generation.fetch_add(1, Ordering::SeqCst);
        let all: Vec<Kept> = std::mem::take(&mut *self.kept());
        let count = all.len();
        all.into_iter().for_each(|chat| self.discard(chat));
        count
    }

    /// As if every kept chat was last used this much earlier.
    #[cfg(test)]
    fn age(&self, by: Duration) {
        for chat in self.kept().iter_mut() {
            chat.used = chat.used.checked_sub(by).expect("a clock that has run this long");
        }
    }

    fn track(&self, tab_id: &str) {
        let mut tabs = self.tabs.lock().unwrap_or_else(|e| e.into_inner());
        if tabs.insert(tab_id.to_string()) {
            self.list.write(&*tabs);
        }
    }

    fn untrack(&self, tab_id: &str) {
        let mut tabs = self.tabs.lock().unwrap_or_else(|e| e.into_inner());
        if tabs.remove(tab_id) {
            self.list.write(&*tabs);
        }
    }

    /// Delete the chats the file still lists from a run that was killed: those that are not
    /// this run's (kept, or in a turn right now).
    pub async fn delete_leftovers(&self, tachyon: &TachyonClient) {
        let mine = || self.tabs.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect();
        if self.list.delete_leftovers(tachyon, mine).await > 0 {
            self.list.write(&*self.tabs.lock().unwrap_or_else(|e| e.into_inner()));
        }
    }

    /// Before a head is sent on its own into a new chat. Some: no chat sent this head lately, so
    /// this one goes first and the others with the same head wait for it (then they read it from
    /// the cache instead of paying for it too); call `sent` on it once the head's reply has ended.
    /// None: the head is cached, send right away.
    pub(super) async fn head_turn(&self, key: &str) -> Option<HeadTurn> {
        let slot = {
            let mut heads = self.heads.lock().unwrap_or_else(|e| e.into_inner());
            if heads.len() >= HEADS_REMEMBERED {
                heads.retain(|_, slot| slot.try_lock().map_or(true, |at| at.is_some_and(|at| at.elapsed() < HEAD_WARM)));
            }
            heads.entry(key.to_string()).or_default().clone()
        };
        let last = slot.lock_owned().await;
        match *last {
            Some(at) if at.elapsed() < HEAD_WARM => None,
            _ => Some(HeadTurn(last)),
        }
    }
}

/// See Sessions::head_turn.
pub(super) struct HeadTurn(tokio::sync::OwnedMutexGuard<Option<Instant>>);

impl HeadTurn {
    pub(super) fn sent(mut self) {
        *self.0 = Some(Instant::now());
    }
}

/// How a request's chat came about, for the request log (see RequestRecord.chat in src/api.ts).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    /// Continues the chat kept for its conversation.
    Continued,
    /// The same, after taking the chat's last turn back out.
    Resumed,
    /// A new chat: the conversation has no reply yet.
    First,
    /// A new chat: no kept chat holds this history.
    Unmatched,
    /// A new chat: the kept one would pass the model's capacity.
    Full,
    /// A new chat: the kept one could not be used.
    Unusable,
    /// Not kept: session reuse is off.
    Off,
    /// Not kept: a free model.
    Free,
    /// Not kept: a request that stands alone (a web search, a prefilled reply).
    Single,
}

impl Origin {
    pub(super) fn name(self) -> &'static str {
        match self {
            Origin::Continued => "continued",
            Origin::Resumed => "resumed",
            Origin::First => "first",
            Origin::Unmatched => "unmatched",
            Origin::Full => "full",
            Origin::Unusable => "unusable",
            Origin::Off => "off",
            Origin::Free => "free",
            Origin::Single => "single",
        }
    }
}

#[cfg(test)]
mod tests;
