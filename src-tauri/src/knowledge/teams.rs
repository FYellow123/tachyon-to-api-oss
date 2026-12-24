//! Microsoft Teams chats, channels and meetings, from what the Teams app on this computer keeps
//! for itself (the user's choice, 2026-12-23): Teams on the web is blocked in the company, and its
//! interfaces want an app registration. The files are only read (store.rs), what is in them stays
//! in memory and is let go when nobody asked for a while; nothing is sent to Teams.
//!
//! The user switches it on, may leave chats out ([knowledge.teams] excluded), and privacy.rs keeps
//! what is not about work from the models. What the app keeps is not everything: the chats are
//! complete, channels as far as they were opened.

mod library;
mod privacy;
mod store;
mod text;
mod value;

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

use super::search::{clip, showing, squash, EXCERPT_CHARS};
use crate::config;
use library::{Chat, Message};
pub use library::{Kind, Team};

/// Read anew when older than this: Teams writes all the time, and reading takes a second or two.
const FRESH: Duration = Duration::from_secs(60);
/// Let go of the messages this long after the last question.
const KEEP: Duration = Duration::from_secs(15 * 60);
/// Messages shown before and after the one that is read (not in a channel: there, its thread).
const AROUND: usize = 20;
/// Messages of a chat read by itself: the newest.
const NEWEST: usize = 100;
/// Since macOS 27 the system refuses an app the data of another one, without asking the user.
const BLOCKED: &str = "macOS does not let this app read the Teams app's data. The user has to allow it: System Settings > \
Privacy & Security > Files & Folders > Tachyon to API > Microsoft Teams";

pub struct Teams {
    /// The IndexedDB folder of the Teams app's work account; None: no such app on this system.
    profile: Option<PathBuf>,
    kept: Arc<Mutex<Option<Kept>>>,
    /// The chats without their messages, for the window: kept while Teams is switched on.
    known: Mutex<Option<Arc<Vec<Known>>>>,
    /// The system refused the last reading: the user has to allow it (macOS).
    blocked: AtomicBool,
    /// One reading at a time.
    reading: tokio::sync::Mutex<()>,
}

struct Kept {
    chats: Arc<Vec<Chat>>,
    read: Instant,
    used: Instant,
}

/// A chat for the window's list of what is searched.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Known {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub team: Option<Team>,
    /// Of its last message, ms since 1970.
    pub last: i64,
}

impl Known {
    fn levels(&self) -> Vec<&str> {
        library::levels(&self.id, self.team.as_ref(), self.kind)
    }
}

/// The chats, and which of them, of their teams and of the kinds are left out.
#[derive(Debug, PartialEq, Serialize)]
pub struct ChatList {
    pub chats: Arc<Vec<Known>>,
    pub excluded: Vec<String>,
}

/// One choice in the window's list: leave a chat, a team or a kind out, or take it back in.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Choice {
    pub level: String,
    /// The levels it is in, the nearest first.
    pub above: Vec<String>,
    /// The levels in it: they follow it.
    pub below: Vec<String>,
}

/// Where the Teams app (the one from 2023 on) keeps its work account's data: the same folders on
/// both systems, on a Mac in the app's container.
fn default_profile() -> Option<PathBuf> {
    let app = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Packages\MSTeams_8wekyb3d8bbwe\LocalCache\Microsoft\MSTeams")
    } else if cfg!(target_os = "macos") {
        std::env::home_dir()?.join("Library/Containers/com.microsoft.teams2/Data/Library/Application Support/Microsoft/MSTeams")
    } else {
        return None;
    };
    Some(app.join("EBWebView").join("WV2Profile_tfw").join("IndexedDB"))
}

/// It is macOS that keeps the app from the Teams app's data.
fn refused(error: &io::Error) -> bool {
    cfg!(target_os = "macos") && error.kind() == io::ErrorKind::PermissionDenied
}

fn fold(text: &str) -> String {
    text.nfkc().flat_map(char::to_lowercase).collect()
}

fn when(ms: i64, format: &str) -> String {
    chrono::DateTime::from_timestamp_millis(ms).map(|t| t.with_timezone(&chrono::Local).format(format).to_string()).unwrap_or_default()
}

impl Default for Teams {
    fn default() -> Self {
        Self::at(default_profile())
    }
}

impl Teams {
    pub fn at(profile: Option<PathBuf>) -> Self {
        Self { profile, kept: Arc::default(), known: Mutex::default(), blocked: AtomicBool::new(false), reading: tokio::sync::Mutex::new(()) }
    }

    /// The Teams app has data on this computer. On a Mac only whether its folder is there: listing
    /// it makes the system tell the user that it was blocked, which nobody wants who has Teams
    /// switched off here.
    pub fn found(&self) -> bool {
        self.profile.as_ref().is_some_and(|profile| match cfg!(target_os = "macos") {
            true => profile.is_dir(),
            false => library::databases(profile).is_ok_and(|databases| !databases.is_empty()),
        })
    }

    /// The system refused the last reading.
    pub fn blocked(&self) -> bool {
        self.blocked.load(Ordering::Relaxed)
    }

    /// Whether the system still refuses (it is asked again, nothing is read).
    pub fn still_blocked(&self) -> bool {
        let refused = |profile: &PathBuf| library::databases(profile).is_err_and(|e| refused(&e));
        let blocked = self.profile.as_ref().is_some_and(refused);
        self.blocked.store(blocked, Ordering::Relaxed);
        blocked
    }

    fn kept(&self) -> MutexGuard<'_, Option<Kept>> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn known(&self) -> Option<Arc<Vec<Known>>> {
        self.known.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Let go of what was read.
    pub fn forget(&self) {
        *self.kept() = None;
        *self.known.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.blocked.store(false, Ordering::Relaxed);
    }

    fn fresh(&self) -> Option<Arc<Vec<Chat>>> {
        let mut kept = self.kept();
        let kept = kept.as_mut().filter(|kept| kept.read.elapsed() < FRESH)?;
        kept.used = Instant::now();
        Some(kept.chats.clone())
    }

    async fn chats(&self) -> Result<Arc<Vec<Chat>>, String> {
        let _one = self.reading.lock().await;
        if let Some(chats) = self.fresh() {
            return Ok(chats);
        }
        let profile = self.profile.clone().ok_or("Teams messages can be searched on Windows and macOS only")?;
        let started = Instant::now();
        let read = tokio::task::spawn_blocking(move || library::read(&profile)).await;
        let refused = matches!(&read, Ok(Err(e)) if refused(e));
        self.blocked.store(refused, Ordering::Relaxed);
        let chats = match read {
            Ok(Ok(chats)) => Arc::new(chats),
            Ok(Err(_)) if refused => return Err(BLOCKED.into()),
            Ok(Err(e)) => return Err(format!("cannot read what the Teams app keeps on this computer: {e}")),
            Err(_) => return Err("reading what the Teams app keeps on this computer failed".into()),
        };
        let messages: usize = chats.iter().map(|chat| chat.messages.len()).sum();
        log::info!("read {messages} Teams messages in {} chats in {} ms", chats.len(), started.elapsed().as_millis());
        let now = Instant::now();
        *self.kept() = Some(Kept { chats: chats.clone(), read: now, used: now });
        let known = |chat: &Chat| Known { id: chat.id.clone(), name: chat.name.clone(), kind: chat.kind, team: chat.team.clone(), last: chat.last() };
        *self.known.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(chats.iter().map(known).collect()));
        self.let_go_later();
        Ok(chats)
    }

    fn let_go_later(&self) {
        let kept = Arc::downgrade(&self.kept);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(KEEP).await;
                let Some(kept) = kept.upgrade() else { return };
                let mut kept = kept.lock().unwrap_or_else(|e| e.into_inner());
                if kept.as_ref().is_none_or(|kept| kept.used.elapsed() >= KEEP) {
                    *kept = None;
                    return;
                }
            }
        });
    }

    /// Every chat, for the user to choose from: as last read, when there is that and `fresh` does
    /// not ask for them as they are now.
    pub async fn list(&self, cfg: &config::Teams, fresh: bool) -> Result<ChatList, String> {
        if fresh || self.known().is_none() {
            self.chats().await?;
        }
        let chats = self.known().ok_or("Teams was switched off")?;
        let mut excluded: Vec<String> = Vec::new();
        for chat in chats.iter() {
            let levels = chat.levels();
            for (i, level) in levels.iter().enumerate() {
                if cfg.out(&levels[i..]) && !excluded.iter().any(|e| e == level) {
                    excluded.push(level.to_string());
                }
            }
        }
        Ok(ChatList { chats, excluded })
    }

    /// How many chats there are, and how many of them are left out; None: not read yet.
    pub fn count(&self, cfg: &config::Teams) -> Option<(usize, usize)> {
        let chats = self.known()?;
        Some((chats.len(), chats.iter().filter(|chat| cfg.out(&chat.levels())).count()))
    }

    /// The messages with the words of `query`, as a section of the search's answer.
    pub async fn search(&self, cfg: &config::Teams, query: &str, limit: usize) -> Result<String, String> {
        let query = Query::parse(query)?;
        let chats = self.chats().await?;
        let cfg = cfg.clone();
        tokio::task::spawn_blocking(move || found(&chats, &cfg, &query, limit)).await.map_err(|_| "the search failed".to_string())
    }

    /// One message with what is around it, or a chat's newest messages.
    pub async fn read(&self, cfg: &config::Teams, target: &Target) -> Result<String, String> {
        let chats = self.chats().await?;
        // One that is left out is not told from one that is not there.
        let gone = || "this Teams chat or message is not there (or the user has left it out of the search)".to_string();
        let chat = chats.iter().find(|chat| chat.id == target.chat && !cfg.out(&chat.levels())).ok_or_else(gone)?;
        let messages = &chat.messages;
        let (shown, at): (Vec<&Message>, _) = match &target.message {
            None => (messages[messages.len().saturating_sub(NEWEST)..].iter().collect(), None),
            Some(id) => {
                let at = messages.iter().position(|m| m.id == *id).filter(|&at| !messages[at].said.hidden).ok_or_else(gone)?;
                let shown = match chat.kind {
                    Kind::Channel => messages.iter().filter(|m| m.thread == messages[at].thread).collect(),
                    _ => messages[at.saturating_sub(AROUND)..messages.len().min(at + AROUND + 1)].iter().collect(),
                };
                (shown, Some(id))
            }
        };
        let mut text = format!("# Teams: {}\n", chat.label());
        if let Some(id) = at {
            text.push_str(&format!("{}\n", link(chat, id)));
        }
        let mut hidden = 0;
        for message in shown {
            if message.said.hidden {
                hidden += 1;
                continue;
            }
            let mark = if at == Some(&message.id) { "▶ " } else { "" };
            text.push_str(&format!("\n{mark}[{}] {}:{}\n", when(message.said.at, "%Y-%m-%d %H:%M"), message.who, subject(message)));
            text.push_str(&format!("{}\n", message.said.text.trim()));
        }
        if hidden > 0 {
            text.push_str(&format!("\n({hidden} message(s) here are not shown: they look personal.)\n"));
        }
        Ok(text)
    }
}

fn subject(message: &Message) -> String {
    if message.said.subject.is_empty() { String::new() } else { format!(" 【{}】", message.said.subject) }
}

/// The message in the Teams app.
fn link(chat: &Chat, message: &str) -> String {
    let context = if chat.kind == Kind::Channel { "" } else { "?context=%7B%22contextType%22%3A%22chat%22%7D" };
    format!("https://teams.microsoft.com/l/message/{}/{message}{context}", super::encode(&chat.id))
}

/// What is looked for: words, and the filters from:, in:, after: and before:.
#[derive(Debug, Default, PartialEq)]
struct Query {
    words: Vec<String>,
    from: Option<String>,
    chat: Option<String>,
    after: Option<i64>,
    before: Option<i64>,
}

impl Query {
    fn parse(text: &str) -> Result<Query, String> {
        let mut query = Query::default();
        for part in parts(text) {
            let folded = fold(&part);
            match folded.split_once(':').map(|(name, value)| (name, value.trim())) {
                Some((_, "")) if ["from:", "in:", "after:", "before:"].contains(&folded.as_str()) => {}
                Some(("from", value)) => query.from = Some(value.into()),
                Some(("in", value)) => query.chat = Some(value.into()),
                Some((name @ ("after" | "before"), value)) => {
                    let day = day(value).ok_or_else(|| format!("{name}: takes a day, like {name}:2026-12-01"))?;
                    *(if name == "after" { &mut query.after } else { &mut query.before }) = Some(day);
                }
                _ if !query.words.contains(&folded) && !folded.is_empty() => query.words.push(folded),
                _ => {}
            }
        }
        if query == Query::default() {
            return Err("it needs a query".into());
        }
        Ok(query)
    }
}

/// Split at spaces, but not inside "…".
fn parts(text: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' | '“' | '”' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => parts.push(String::new()),
            c => parts.last_mut().expect("never empty").push(c),
        }
    }
    parts.retain(|part| !part.trim().is_empty());
    parts
}

/// When a day begins here.
fn day(text: &str) -> Option<i64> {
    let day = chrono::NaiveDate::parse_from_str(&text.replace('/', "-"), "%Y-%m-%d").ok()?;
    day.and_hms_opt(0, 0, 0)?.and_local_timezone(chrono::Local).earliest().map(|t| t.timestamp_millis())
}

struct Hit<'a> {
    chat: &'a Chat,
    message: &'a Message,
    words: usize,
}

fn found(chats: &[Chat], cfg: &config::Teams, query: &Query, limit: usize) -> String {
    let mut hits: Vec<Hit<'_>> = Vec::new();
    let mut hidden = 0;
    for chat in chats.iter().filter(|chat| !cfg.out(&chat.levels())) {
        let name = if chat.private_name { String::new() } else { fold(&chat.name) };
        if query.chat.as_ref().is_some_and(|wanted| !name.contains(wanted)) {
            continue;
        }
        for message in &chat.messages {
            let at = message.said.at;
            if query.after.is_some_and(|after| at < after) || query.before.is_some_and(|before| at >= before) {
                continue;
            }
            if query.from.as_ref().is_some_and(|from| !fold(&message.who).contains(from)) {
                continue;
            }
            let said = fold(&format!("{}\n{}", message.said.subject, message.said.text));
            // A word may be in the chat's name, but one at least is in what was said.
            let in_text = query.words.iter().filter(|word| said.contains(*word)).count();
            let words = query.words.iter().filter(|word| said.contains(*word) || name.contains(*word)).count();
            if !query.words.is_empty() && in_text == 0 {
                continue;
            }
            if message.said.hidden {
                hidden += usize::from(words == query.words.len());
            } else {
                hits.push(Hit { chat, message, words });
            }
        }
    }
    // Those with all the words; when there are none, those with the most.
    let most = hits.iter().map(|hit| hit.words).max().unwrap_or(0);
    let partly = most < query.words.len();
    // One word of many says little: a miss is a miss.
    let enough = !partly || most * 2 >= query.words.len();
    hits.retain(|hit| hit.words == most && enough);
    hits.sort_by_key(|hit| std::cmp::Reverse(hit.message.said.at));
    let total = hits.len();
    hits.truncate(limit);
    let mut text = format!("## Teams messages — {total} match(es){}\n", showing(total as u64, hits.len()));
    if partly && total > 0 {
        text.push_str(&format!("(None has every word; these have {most} of {}.)\n", query.words.len()));
    }
    for (i, hit) in hits.iter().enumerate() {
        let (chat, message) = (hit.chat, hit.message);
        text.push_str(&format!("{}. {} — {} · {}{}\n", i + 1, message.who, chat.label(), when(message.said.at, "%Y-%m-%d %H:%M"), subject(message)));
        text.push_str(&format!("   id: teams:{}/{} · {}\n", chat.id, message.id, link(chat, &message.id)));
        text.push_str(&format!("   {}\n", excerpt(&message.said.text, &query.words)));
    }
    if hidden > 0 {
        text.push_str(&format!("({hidden} more match but are not shown: they look personal.)\n"));
    }
    text
}

/// The part of the text around the first of the words.
fn excerpt(text: &str, words: &[String]) -> String {
    let text = squash(text);
    let folded: Vec<String> = text.chars().map(|c| fold(&c.to_string())).collect();
    let mut at = 0;
    'search: for start in 0..folded.len() {
        for word in words {
            let first = word.chars().next();
            if folded[start].chars().next() == first && folded[start..].iter().take(word.chars().count()).map(String::as_str).collect::<String>().starts_with(word.as_str()) {
                at = start;
                break 'search;
            }
        }
    }
    let from = at.saturating_sub(EXCERPT_CHARS / 3);
    let part: String = text.chars().skip(from).collect();
    format!("{}{}", if from > 0 { "…" } else { "" }, clip(&part, EXCERPT_CHARS))
}

/// What an id or a link of Teams stands for.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    chat: String,
    /// None: the chat itself.
    message: Option<String>,
}

/// `teams:<chat>/<message>`, `teams:<chat>`, or a link to a message ("Copy link" in Teams).
pub fn parse_id(id: &str) -> Option<Target> {
    let id = id.trim();
    let path = match id.split_at_checked(6) {
        Some((scheme, path)) if scheme.eq_ignore_ascii_case("teams:") => path.to_string(),
        _ => {
            let url = url::Url::parse(id).ok().filter(|url| matches!(url.host_str(), Some("teams.microsoft.com" | "teams.cloud.microsoft")))?;
            let path = url.path().strip_prefix("/l/message/")?;
            percent_encoding::percent_decode_str(path).decode_utf8().ok()?.into_owned()
        }
    };
    let (chat, message) = path.trim_matches('/').split_once('/').map_or((path.trim_matches('/'), None), |(chat, message)| (chat, Some(message)));
    (!chat.is_empty()).then(|| Target { chat: chat.into(), message: message.map(Into::into) })
}

#[cfg(test)]
pub(super) mod tests;
