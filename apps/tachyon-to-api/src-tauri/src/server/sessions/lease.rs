//! A request's hold on its Tachyon chat (see sessions.rs): making or taking back the chat,
//! what the turn puts into it, and what becomes of it when the request ends.

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use serde_json::Value;

use super::{Kept, Sessions, Undo, SETTLE};
use crate::attachments::Attachment;
use crate::tachyon::{TachyonClient, TachyonError};

/// A request's hold on its Tachyon chat, shared by everything that works on the request. When
/// the last holder lets go (the request ended, or its client went away), the chat is kept for
/// the next turn or deleted.
pub(in crate::server) struct Lease {
    sessions: Arc<Sessions>,
    state: Mutex<Hold>,
}

struct Hold {
    chat: Option<Kept>,
    /// Keep the chat after the turn (session reuse applies to the request).
    keep: bool,
    /// [tachyon] delete_sessions.
    delete: bool,
    /// What the chat was kept under when the turn took it, to go back to.
    before: Option<Undo>,
    /// Exchanges to take out of the chat before it can be used (it was found by its `undo`).
    rollback: usize,
    /// The turn changed the chat.
    touched: bool,
    exchanges: usize,
    /// Characters sent to Tachyon in this turn.
    sent_chars: usize,
    /// The turn ended as the client saw it: the fingerprint to keep the chat under, and whether
    /// its last reply went on after its tool calls.
    after: Option<(String, bool)>,
    generation: u64,
}

impl std::fmt::Debug for Lease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Lease")
    }
}

impl Lease {
    fn with(sessions: &Arc<Sessions>, keep: bool, delete: bool) -> Hold {
        Hold {
            chat: None,
            keep,
            delete,
            before: None,
            rollback: 0,
            touched: false,
            exchanges: 0,
            sent_chars: 0,
            after: None,
            generation: sessions.generation.load(Ordering::SeqCst),
        }
    }

    /// For a turn in a new chat; `keep`: kept for the conversation's next turn, else deleted.
    pub(in crate::server) fn new(sessions: &Arc<Sessions>, keep: bool, delete: bool) -> Arc<Self> {
        Arc::new(Lease { sessions: sessions.clone(), state: Mutex::new(Self::with(sessions, keep, delete)) })
    }

    /// For a turn that continues a kept chat: the one that holds the conversation with one of
    /// these fingerprints. Also returns which fingerprint.
    pub(in crate::server) fn find(sessions: &Arc<Sessions>, keys: &[String], delete: bool) -> Option<(Arc<Self>, usize)> {
        let (mut chat, n, undo) = sessions.take(keys)?;
        let mut hold = Self::with(sessions, true, delete);
        chat.delete = delete;
        if undo {
            let undo = chat.undo.clone().expect("found by its undo");
            hold.rollback = undo.exchanges;
            hold.before = Some(undo);
        } else {
            let key = chat.key.clone().expect("found by its key");
            hold.before = Some(Undo { key, exchanges: 0, bytes: chat.bytes, dropped: chat.dropped });
        }
        hold.chat = Some(chat);
        Some((Arc::new(Lease { sessions: sessions.clone(), state: Mutex::new(hold) }), n))
    }

    fn hold(&self) -> MutexGuard<'_, Hold> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The turn continues a kept chat (rather than starting one).
    pub(in crate::server) fn continues(&self) -> bool {
        self.hold().before.is_some()
    }

    /// The chat is kept after the turn.
    pub(in crate::server) fn keeps(&self) -> bool {
        self.hold().keep
    }

    /// The turn must take the chat's last turn back out first.
    pub(in crate::server) fn resumes(&self) -> bool {
        self.hold().rollback > 0
    }

    /// What the chat holds, in bytes, when this turn's messages are added to it.
    pub(in crate::server) fn bytes(&self) -> usize {
        let hold = self.hold();
        match (&hold.before, &hold.chat) {
            (Some(before), _) if hold.rollback > 0 => before.bytes,
            (_, Some(chat)) => chat.bytes,
            _ => 0,
        }
    }

    /// The chat's last reply (the one this turn follows) went on after its tool calls.
    pub(in crate::server) fn dropped(&self) -> bool {
        let hold = self.hold();
        match (&hold.before, &hold.chat) {
            (Some(before), _) if hold.rollback > 0 => before.dropped,
            (_, Some(chat)) => chat.dropped,
            _ => false,
        }
    }

    /// The tool namespaces of the chat's last message (None: it has no message yet).
    pub(in crate::server) fn namespaces(&self) -> Option<Value> {
        self.hold().chat.as_ref().and_then(|chat| chat.namespaces.clone())
    }

    /// The file is attached in the chat already.
    pub(in crate::server) fn has_file(&self, file_id: &str) -> bool {
        self.hold().chat.as_ref().is_some_and(|chat| chat.files.contains(file_id))
    }

    /// Nothing of this turn is in the chat yet.
    pub(in crate::server) fn unsent(&self) -> bool {
        self.hold().exchanges == 0
    }

    /// Characters sent to Tachyon in this turn so far.
    pub(in crate::server) fn sent_chars(&self) -> usize {
        self.hold().sent_chars
    }

    /// The turn's chat, ready for its next message: (tab id, session id, whether it has no
    /// message yet). Makes the chat if there is none yet (`fresh`: not one made ahead), and takes
    /// the kept chat's last turn back out if that is why it was found.
    pub(in crate::server) async fn chat(&self, tachyon: &TachyonClient, fresh: bool) -> Result<(String, String, bool), TachyonError> {
        let existing = {
            let hold = self.hold();
            hold.chat.as_ref().map(|chat| (chat.tab_id.clone(), chat.session_id.clone(), chat.bytes == 0, hold.rollback))
        };
        let Some((tab_id, session_id, empty, rollback)) = existing else {
            let (tab_id, session_id) = tachyon.create_session(fresh).await?;
            let mut hold = self.hold();
            // Also a chat that is deleted when its turn ends: it left the list of the chats made
            // ahead when it was taken, and a killed app's must be in some list to be deleted.
            if hold.keep || hold.delete {
                self.sessions.track(&tab_id);
            }
            hold.chat = Some(Kept {
                tachyon: tachyon.clone(),
                tab_id: tab_id.clone(),
                session_id: session_id.clone(),
                key: None,
                undo: None,
                bytes: 0,
                used: Instant::now(),
                files: HashSet::new(),
                namespaces: None,
                holder: false,
                delete: hold.delete,
                dropped: false,
            });
            return Ok((tab_id, session_id, true));
        };
        if rollback > 0 {
            self.hold().touched = true; // from here on the chat is not what it was kept as
            for _ in 0..rollback {
                tachyon.delete_latest(&session_id, SETTLE).await?;
            }
            let mut hold = self.hold();
            hold.rollback = 0;
            let before = hold.before.clone().expect("a chat found by its undo");
            let chat = hold.chat.as_mut().expect("the chat");
            (chat.bytes, chat.dropped) = (before.bytes, before.dropped);
        }
        Ok((tab_id, session_id, empty))
    }

    /// The chat cannot be used: delete it. The next `chat` makes a new one, which continues nothing.
    pub(in crate::server) fn abandon(&self) {
        let chat = {
            let mut hold = self.hold();
            hold.before = None;
            hold.rollback = 0;
            hold.touched = false;
            hold.exchanges = 0;
            hold.chat.take()
        };
        if let Some(chat) = chat {
            self.sessions.discard(chat);
        }
    }

    /// A message (the body of its request) went into the chat; its reply is on the way.
    pub(in crate::server) fn sent(&self, payload: &Value, attached: &[Attachment]) {
        let text = payload["userMessage"].as_str().unwrap_or_default();
        let mut hold = self.hold();
        hold.touched = true;
        hold.exchanges += 1;
        hold.sent_chars += text.chars().count();
        if let Some(chat) = hold.chat.as_mut() {
            chat.bytes += text.len();
            chat.files.extend(attached.iter().map(|a| a.file_id.clone()));
            chat.namespaces = Some(payload["toolNamespaces"].clone());
        }
    }

    /// The reply to the last message has ended: what it added to the chat.
    pub(in crate::server) fn replied(&self, bytes: usize) {
        if let Some(chat) = self.hold().chat.as_mut() {
            chat.bytes += bytes;
        }
    }

    /// The chat is the first to reference an uploaded file: it stays until the app quits.
    pub(in crate::server) fn holds_file(&self) {
        if let Some(chat) = self.hold().chat.as_mut() {
            chat.holder = true;
        }
    }

    /// The turn ended and the client has its reply: keep the chat under `key`, the fingerprint
    /// of the conversation with that reply.
    pub(in crate::server) fn commit(&self, key: String, dropped: bool) {
        self.hold().after = Some((key, dropped));
    }
}

impl Lease {
    /// Let go of the chat: keep it for the conversation's next turn, or delete it. Done when
    /// the turn has ended (before the client is told, so that its next request finds the chat),
    /// and at the latest when the request is dropped.
    pub(in crate::server) fn settle(&self) {
        let mut hold = self.hold();
        let hold = &mut *hold;
        let Some(mut chat) = hold.chat.take() else { return };
        let current = hold.generation == self.sessions.generation.load(Ordering::SeqCst);
        if !hold.keep || !current {
            return self.sessions.discard(chat);
        }
        chat.used = Instant::now();
        match (hold.after.take(), hold.before.take()) {
            // The turn ended as the client saw it.
            (Some((key, dropped)), before) => {
                chat.key = Some(key);
                chat.dropped = dropped;
                chat.undo = before.map(|before| Undo { exchanges: hold.exchanges, ..before });
            }
            // Nothing happened in the chat: it is what it was.
            (None, Some(_)) if !hold.touched => {}
            // The turn did not end (the client went away, an error): what it put into the chat
            // can be taken out again by the request that has the history from before.
            (None, Some(before)) => {
                chat.key = (hold.exchanges == 0 && hold.rollback == 0).then(|| before.key.clone());
                chat.undo = (chat.key.is_none() && hold.rollback == 0).then_some(Undo { exchanges: hold.exchanges, ..before });
                if chat.key.is_none() && chat.undo.is_none() {
                    return self.sessions.discard(chat); // half taken back: nobody knows what it holds
                }
            }
            // A new chat whose first turn did not end: nothing to go back to.
            (None, None) => return self.sessions.discard(chat),
        }
        self.sessions.keep(chat);
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.settle();
    }
}

/// The body of a message that continues a chat with only a note (no attachments): the model,
/// effort and tool namespaces of `payload`, the message it follows.
pub(in crate::server) fn note_payload(payload: &Value, text: &str) -> Value {
    // Field by field, in the same order: the message it replaces may be the whole prompt, not
    // worth copying.
    let mut note = serde_json::Map::new();
    for (key, value) in payload.as_object().into_iter().flatten() {
        let value = match key.as_str() {
            "userMessage" => Value::String(text.to_string()),
            "attachedItems" => Value::Array(Vec::new()),
            _ => value.clone(),
        };
        note.insert(key.clone(), value);
    }
    note.entry("userMessage").or_insert_with(|| Value::String(text.to_string()));
    note.entry("attachedItems").or_insert_with(|| Value::Array(Vec::new()));
    Value::Object(note)
}
