//! The messages the Teams client on this computer keeps, read into memory: every chat with its
//! messages in order, privacy.rs's word on each. Nothing of it is written anywhere.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::privacy::{self, Draft};
use super::store;
use super::text::plain;
use super::value::{key, utf16_be, value, Js, Key};

/// At most this many files are read at a time.
const THREADS: usize = 6;
/// How long the Teams app may go on replacing its files. Well under what a search waits for one
/// system (search.rs, 45 s).
const SETTLES_WITHIN: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Channel,
    Group,
    Meeting,
    OneToOne,
}

impl Kind {
    /// None: not a chat between people (what Teams keeps for itself: 48:notes, 48:calllogs, …).
    fn of(id: &str) -> Option<Kind> {
        match id {
            _ if id.starts_with("19:meeting_") => Some(Kind::Meeting),
            _ if id.contains("@thread.tacv2") || id.contains("@thread.skype") => Some(Kind::Channel),
            _ if id.contains("@unq.gbl.spaces") => Some(Kind::OneToOne),
            _ if id.contains("@thread.v2") => Some(Kind::Group),
            _ => None,
        }
    }

    /// The kind as a level of [knowledge.teams] excluded and included.
    pub fn level(self) -> &'static str {
        match self {
            Kind::Channel => "kind:channel",
            Kind::Group => "kind:group",
            Kind::Meeting => "kind:meeting",
            Kind::OneToOne => "kind:one_to_one",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Channel => "channel",
            Kind::Group => "group chat",
            Kind::Meeting => "meeting chat",
            Kind::OneToOne => "one-to-one chat",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Message {
    pub id: String,
    /// The post it answers, in a channel (its own id: it is the post).
    pub thread: String,
    pub who: String,
    pub said: Draft,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Chat {
    pub id: String,
    pub kind: Kind,
    /// "Team > Channel", a chat's or meeting's name, or who the one-to-one chat is with.
    pub name: String,
    /// The name is private: the models are not told it.
    pub private_name: bool,
    pub team: Option<Team>,
    pub messages: Vec<Message>,
}

/// The team a channel is in.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Team {
    /// Its level in [knowledge.teams]: "team:" and its id.
    pub id: String,
    pub name: String,
    /// The channel's own name in it; empty: the team's first channel, "General".
    pub channel: String,
}

/// What the user can leave out that has a chat in it, itself first (config::Teams::out).
pub(super) fn levels<'a>(id: &'a str, team: Option<&'a Team>, kind: Kind) -> Vec<&'a str> {
    [Some(id), team.map(|team| team.id.as_str()), Some(kind.level())].into_iter().flatten().collect()
}

impl Chat {
    pub fn levels(&self) -> Vec<&str> {
        levels(&self.id, self.team.as_ref(), self.kind)
    }

    /// What the models hear of it.
    pub fn label(&self) -> String {
        match self.private_name || self.name.is_empty() {
            true => self.kind.label().to_string(),
            false => format!("{} ({})", self.name, self.kind.label()),
        }
    }

    pub fn last(&self) -> i64 {
        self.messages.last().map_or(0, |m| m.said.at)
    }
}

/// The databases of the Teams client's work account under `profile` (its IndexedDB folder).
pub(super) fn databases(profile: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(profile) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?.flatten(),
    };
    let found = entries
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with("https_teams.") && name.ends_with(".indexeddb.leveldb")
        })
        .map(|entry| entry.path())
        .collect();
    Ok(found)
}

/// A message as it is kept, before anything is decided about it.
struct Raw {
    chat: String,
    version: f64,
    /// `said.hidden`: deleted, or nothing a person wrote. It still replaces an older version.
    message: Message,
    mine: bool,
}

#[derive(Default)]
struct Title {
    version: f64,
    topic: String,
    team: String,
    space: String,
    long: String,
}

/// Records by their keys: the sequence number, and what is in it (None: deleted, or nothing of use).
type Rows = HashMap<Vec<u8>, (u64, Option<Row>)>;

enum Row {
    Messages(Vec<Raw>),
    Chat(String, Title),
}

/// Every chat with something a person wrote, the ones used last first.
pub(super) fn read(profile: &Path) -> io::Result<Vec<Chat>> {
    let databases = databases(profile)?;
    if databases.is_empty() {
        return Err(io::Error::other("the Teams app has no messages on this computer (it has to be installed and logged in to)"));
    }
    let mut messages: HashMap<(String, String), Raw> = HashMap::new();
    let mut titles: HashMap<String, Title> = HashMap::new();
    for folder in databases {
        for row in rows_of(&folder)? {
            match row {
                // The client keeps one database for each display language it was used in: the
                // newest version of a message counts (it may have been edited or deleted since).
                Row::Messages(raws) => {
                    for raw in raws {
                        let place = (raw.chat.clone(), raw.message.id.clone());
                        if messages.get(&place).is_none_or(|kept| kept.version < raw.version) {
                            messages.insert(place, raw);
                        }
                    }
                }
                Row::Chat(id, title) => {
                    if titles.get(&id).is_none_or(|kept| kept.version <= title.version) {
                        titles.insert(id, title);
                    }
                }
            }
        }
    }
    let mut chats: HashMap<String, (Vec<Message>, String)> = HashMap::new();
    for raw in messages.into_values() {
        let message = raw.message;
        if message.said.hidden {
            continue;
        }
        let (list, other) = chats.entry(raw.chat).or_default();
        if !raw.mine && other.is_empty() {
            other.clone_from(&message.who);
        }
        list.push(message);
    }
    // Going through the messages for what is private is half of the work.
    let chats: Vec<Mutex<Option<_>>> = chats.into_iter().map(|chat| Mutex::new(Some(chat))).collect();
    let mut chats: Vec<Chat> = in_parallel(&chats, |waiting| {
        let (id, (messages, other)) = waiting.lock().unwrap_or_else(|e| e.into_inner()).take()?;
        chat(id, messages, &other, &titles)
    })
    .into_iter()
    .flatten()
    .collect();
    chats.sort_by_key(|chat| std::cmp::Reverse(chat.last()));
    Ok(chats)
}

fn chat(id: String, mut messages: Vec<Message>, other: &str, titles: &HashMap<String, Title>) -> Option<Chat> {
    let kind = Kind::of(&id)?;
    let none = Title::default();
    let title = titles.get(&id).unwrap_or(&none);
    let either = |a: &str, b: &str| if a.is_empty() { b.to_string() } else { a.to_string() };
    let mut team_of = None;
    let name = match kind {
        Kind::Channel => {
            let team = either(&title.team, titles.get(&title.space).map_or("", |space| &space.topic));
            if !team.is_empty() && !title.space.is_empty() {
                let channel = if id == title.space || team == title.topic { String::new() } else { title.topic.clone() };
                team_of = Some(Team { id: format!("team:{}", title.space), name: team.clone(), channel });
            }
            match (team.is_empty(), title.topic.is_empty()) {
                (false, false) if team != title.topic => format!("{team} > {}", title.topic),
                (false, _) => team,
                (true, _) => title.topic.clone(),
            }
        }
        Kind::OneToOne => either(&title.long, other),
        Kind::Group | Kind::Meeting => either(&title.topic, &title.long),
    };
    let private_name = kind != Kind::OneToOne && privacy::private_name(&name);
    messages.sort_by(|a, b| (a.said.at, &a.id).cmp(&(b.said.at, &b.id)));
    let mut drafts: Vec<Draft> = messages.iter_mut().map(|m| std::mem::take(&mut m.said)).collect();
    privacy::review(&mut drafts, kind == Kind::OneToOne || private_name);
    for (message, draft) in messages.iter_mut().zip(drafts) {
        message.said = draft;
    }
    Some(Chat { id, kind, name, private_name, team: team_of, messages })
}

/// The newest state of the records that matter in one database folder.
fn rows_of(folder: &Path) -> io::Result<Vec<Row>> {
    once_settled(folder, || rows_once(folder))
}

/// `read` the files of `folder`, whose owner replaces them now and then: a listed one may be gone
/// by the time it is read. After its start the Teams app does so for some ten seconds on end
/// (measured on macOS, 2026-12-26), so there are pauses between the tries.
fn once_settled<T>(folder: &Path, mut read: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let started = Instant::now();
    let mut pause = Duration::from_millis(250);
    loop {
        match read() {
            // Without the folder there is nothing to wait for.
            Err(e) if e.kind() == io::ErrorKind::NotFound && started.elapsed() < SETTLES_WITHIN && folder.is_dir() => {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_secs(2));
            }
            other => return other,
        }
    }
}

fn rows_once(folder: &Path) -> io::Result<Vec<Row>> {
    let files = store::files(folder)?;
    // First the names: which object stores have the messages and the chats.
    let mut databases: HashMap<u64, (u64, String)> = HashMap::new();
    let mut stores: HashMap<(u64, u64), (u64, String)> = HashMap::new();
    for names in in_parallel(&files, |file| names_in(file)) {
        for (seq, name) in names? {
            match name {
                Named::Database(id, name) => newest(&mut databases, id, seq, name),
                Named::Store(place, name) => newest(&mut stores, place, seq, name),
            }
        }
    }
    let wanted: HashMap<(u64, u64), bool> = stores
        .into_iter()
        .filter_map(|(place, (_, store))| {
            let database = &databases.get(&place.0)?.1;
            let messages = database.contains(":replychain-manager:") && store.starts_with("replychains");
            let chats = database.contains(":conversation-manager:") && store == "conversations";
            (messages || chats).then_some((place, messages))
        })
        .collect();
    let mut rows = Rows::new();
    for found in in_parallel(&files, |file| rows_in(file, &wanted)) {
        for (key, (seq, row)) in found? {
            newest(&mut rows, key, seq, row);
        }
    }
    Ok(rows.into_values().filter_map(|(_, row)| row).collect())
}

/// Keep the value with the highest sequence number.
fn newest<K: std::hash::Hash + Eq, V>(kept: &mut HashMap<K, (u64, V)>, key: K, seq: u64, value: V) {
    if kept.get(&key).is_none_or(|(newest, _)| *newest < seq) {
        kept.insert(key, (seq, value));
    }
}

enum Named {
    Database(u64, String),
    Store((u64, u64), String),
}

fn names_in(file: &Path) -> io::Result<Vec<(u64, Named)>> {
    let mut names = Vec::new();
    store::records(file, |bytes, seq, value| match (key(bytes), value) {
        (Some(Key::Database(name)), Some(id)) => names.push((seq, Named::Database(store::little(&id[..id.len().min(8)]) as u64, name))),
        (Some(Key::StoreName { database, store }), Some(name)) => names.push((seq, Named::Store((database, store), utf16_be(name)))),
        _ => {}
    })?;
    Ok(names)
}

/// The newest of each record in one file; `wanted`: the object stores, and whether of messages.
fn rows_in(file: &Path, wanted: &HashMap<(u64, u64), bool>) -> io::Result<Rows> {
    let mut rows = Rows::new();
    store::records(file, |bytes, seq, kept| {
        let Some(Key::Record { database, store }) = key(bytes) else { return };
        let Some(&messages) = wanted.get(&(database, store)) else { return };
        if rows.get(bytes).is_some_and(|(newest, _)| *newest >= seq) {
            return;
        }
        let row = kept.and_then(value).and_then(|record| if messages { chain(&record) } else { conversation(&record) });
        rows.insert(bytes.to_vec(), (seq, row));
    })?;
    Ok(rows)
}

/// `work` on each of the items, some at a time: a few threads, so the computer stays free for others.
fn in_parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, THREADS);
    let next = AtomicUsize::new(0);
    let one = || {
        let mut done = Vec::new();
        while let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) {
            done.push(work(item));
        }
        done
    };
    std::thread::scope(|scope| {
        let running: Vec<_> = (0..threads).map(|_| scope.spawn(one)).collect();
        running.into_iter().flat_map(|thread| thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))).collect()
    })
}

/// A post or message with its replies.
fn chain(record: &Js) -> Option<Row> {
    let chat = record.get("conversationId").text();
    let raws: Vec<Raw> = record.get("messageMap").values().filter_map(|message| raw(message, chat)).collect();
    (!raws.is_empty()).then_some(Row::Messages(raws))
}

fn raw(message: &Js, chain: &str) -> Option<Raw> {
    let chat = Some(message.get("conversationId").text()).filter(|id| !id.is_empty()).unwrap_or(chain);
    Kind::of(chat)?;
    let id = message.get("id").text();
    if id.is_empty() {
        return None;
    }
    let properties = message.get("properties");
    let deleted = properties.get("deletetime").set() || message.get("deletionInfo").get("showMessageAsDeleted").set();
    let written = matches!(message.get("messageType").text(), "Text" | "RichText" | "RichText/Html");
    let mut said = Draft::default();
    if written && !deleted {
        said.at = message.get("originalArrivalTime").number().or_else(|| id.parse().ok()).unwrap_or(0.0) as i64;
        said.subject = plain(properties.get("subject").text());
        said.text = plain(message.get("content").text());
        for file in files(properties.get("files").text()) {
            said.text.push_str(&format!("\n[file: {file}]"));
        }
    }
    said.hidden = said.subject.is_empty() && said.text.trim().is_empty();
    let who = [message.get("imDisplayName").text(), message.get("fromDisplayNameInToken").text()].into_iter().find(|name| !name.is_empty());
    let thread = Some(message.get("parentMessageId").text()).filter(|parent| !parent.is_empty()).unwrap_or(id);
    Some(Raw {
        chat: chat.into(),
        version: message.get("version").number().unwrap_or(0.0),
        mine: message.get("isSentByCurrentUser").set(),
        message: Message { id: id.into(), thread: thread.into(), who: who.unwrap_or("?").into(), said },
    })
}

/// The names of the attached files (a JSON text in the message's properties).
fn files(json: &str) -> Vec<String> {
    let list: Vec<serde_json::Value> = serde_json::from_str(json).unwrap_or_default();
    list.iter().filter_map(|file| file["fileName"].as_str().or(file["title"].as_str())).map(str::to_string).collect()
}

fn conversation(record: &Js) -> Option<Row> {
    let id = record.get("id").text();
    let thread = record.get("threadProperties");
    let first = |names: &[&Js]| names.iter().map(|js| js.text().trim()).find(|text| !text.is_empty()).unwrap_or_default().to_string();
    let title = record.get("chatTitle");
    (!id.is_empty()).then(|| {
        let kept = Title {
            version: record.get("version").number().unwrap_or(0.0),
            topic: first(&[thread.get("topicThreadTopic"), thread.get("topic")]),
            team: first(&[thread.get("spaceThreadTopic")]),
            space: first(&[thread.get("spaceId"), record.get("teamId")]),
            long: first(&[title.get("longTitle"), title.get("shortTitle")]),
        };
        Row::Chat(id.into(), kept)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_that_are_being_replaced_are_waited_for() {
        let gone = || io::Error::from(io::ErrorKind::NotFound);
        let started = Instant::now();
        let mut tries = 0;
        let read = once_settled(&std::env::temp_dir(), || {
            tries += 1;
            if tries < 3 { Err(gone()) } else { Ok(tries) }
        });
        assert_eq!(read.unwrap(), 3);
        assert!(started.elapsed() >= Duration::from_millis(750)); // the pauses: 250 and 500 ms

        // Nothing comes back into a folder that is gone, and another error is not waited out.
        for (folder, error) in [(std::env::temp_dir().join("tta-no-such-folder"), io::ErrorKind::NotFound), (std::env::temp_dir(), io::ErrorKind::PermissionDenied)] {
            let mut tries = 0;
            let read: io::Result<()> = once_settled(&folder, || {
                tries += 1;
                Err(error.into())
            });
            assert_eq!((read.unwrap_err().kind(), tries), (error, 1));
        }
    }
}
