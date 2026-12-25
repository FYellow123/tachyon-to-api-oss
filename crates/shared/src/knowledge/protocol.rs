//! What an app and the knowledge library (a DLL, crates/knowledge) say to each other, as JSON
//! (the C functions that carry it: abi.rs).
//!
//! The app starts the library with a `Setup`, sends it `Command`s (each is answered later) and
//! `Tell`s (done when the call returns; they never call back), and is a `Host` to it: it hears its
//! `Event`s, and answers what it `Ask`s. The windows, the settings file, the tray, the port and
//! the user's notifications are the app's.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Knowledge, KnowledgeCall, KnowledgeStatus, Level, Linked, McpClient};
use crate::problem::Problem;
use crate::requests::Record;

/// What the library is started with.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Setup {
    /// The app's name for people, and its version.
    pub name: String,
    pub version: String,
    pub settings: Settings,
    pub folders: Folders,
    /// The clients that are installed (Kiro too).
    pub installed: Vec<McpClient>,
}

/// The settings the library works with.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub knowledge: Knowledge,
    /// How long a login window waits for the user.
    pub login_seconds: f64,
    /// Keep the tools' answers in the dumps folder.
    pub dumps: bool,
}

/// Where the library keeps its files; None: it does without them.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Folders {
    /// The index of the file server's file names.
    pub index: Option<PathBuf>,
    /// The files the `read` tool hands over as they are.
    pub originals: Option<PathBuf>,
    /// The tools' answers, while they are kept.
    pub dumps: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "tell", rename_all = "snake_case")]
pub enum Tell {
    /// The settings in force now.
    Settings { settings: Box<Settings> },
    Installed { clients: Vec<McpClient> },
    /// The trace log is on: the library's lines below info are wanted too.
    Trace { on: bool },
    /// Delete the files the `read` tool handed over (the app quits).
    ClearOriginals,
    /// The app quits: nothing new is begun.
    Quit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    /// What a client posted to /mcp; answered with a `Reply`.
    Mcp { user_agent: String, body: String },
    /// Send the status there is.
    Show,
    /// The app listens (or could not): check everything, and go on checking.
    Run,
    /// The user changed the settings, which were `old` before.
    Edited { old: Box<Knowledge> },
    Connect { services: Vec<Linked> },
    SetMcp { enabled: bool },
    SetMcpClient { client: McpClient, enabled: bool },
    SetSmb { enabled: bool },
    SetTeams { enabled: bool },
    /// Answered with a `ChatList`.
    TeamsChats { fresh: bool },
    ChooseTeams { choices: Vec<Choice>, excluded: bool },
    /// The user is allowing the app to read the Teams app's data in the system settings.
    AwaitTeams,
    /// Check every system anew, and show that.
    Check,
    /// The main window came to the front: check quietly what was not checked in the last minute.
    Recheck,
    /// Register the MCP server at `url` in the clients that are to have it, and take it out of
    /// `remove`. The app sends it when `Ask::Register` or a new address asks for it, and keeps
    /// everything else that writes the clients' files waiting meanwhile. None: the app does not
    /// listen, only `remove` is done.
    Register { url: Option<String>, key: Option<String>, remove: Vec<McpClient> },
    /// The logins of the app's windows are gone (the user logged out of Tachyon).
    LoggedOut,
}

/// An HTTP answer: its status, and its body as JSON (None: empty).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub status: u16,
    pub body: Option<Value>,
}

/// One choice in the window's list of Teams chats: leave a chat, a team or a kind out, or take it
/// back in.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Choice {
    pub level: String,
    /// The levels it is in, the nearest first.
    pub above: Vec<String>,
    /// The levels in it: they follow it.
    pub below: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// Higher `seq`s are newer: they come from several threads.
    Status { seq: u64, status: Box<KnowledgeStatus> },
    /// For the "recent events", and `text` for the log.
    Note { level: Level, key: String, args: BTreeMap<String, String>, error: Option<Problem>, text: String },
    /// A system does not take its token (SharePoint: its login) any more: the user is told.
    Invalid { service: Linked },
    /// A call of the MCP tools, each time it changes.
    Record { record: Box<Record> },
    Call { call: KnowledgeCall },
    Log { level: String, target: String, text: String },
    /// Close a login window (one that is gone already is fine).
    CloseWindow { window: u64 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
pub enum Ask {
    /// Save the settings `new`, made from `base`; answered with a `Saved`.
    Save { base: Box<Knowledge>, new: Box<Knowledge> },
    /// The registrations are to be brought up to date (`Command::Register`); answered when done.
    Register { remove: Vec<McpClient> },
    /// Open a login window at `url`; answered with its number.
    OpenWindow { label: String, name: String, visible: bool, url: String },
    /// Another login page in it.
    Go { window: u64, name: String, url: String },
    /// Answered with a `WindowState`; the cookies are those the window's session has for `base`.
    Window { window: u64, base: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "saved", rename_all = "snake_case")]
pub enum Saved {
    Done,
    /// The settings are not `base` any more but these: nothing was saved.
    Stale { settings: Box<Knowledge> },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WindowState {
    /// The user closed it, or it is gone.
    pub closed: bool,
    /// The page it shows (None: none yet).
    pub page: Option<String>,
    /// As a Cookie header.
    pub cookies: Option<String>,
    /// Why the cookies could not be read.
    pub error: Option<Problem>,
}

/// The app, as the library sees it. Called from the library's own threads, several at once.
pub trait Host: Send + Sync + 'static {
    fn event(&self, event: Event);
    /// May take its time.
    fn ask(&self, ask: Ask) -> Result<Value, Problem>;
}
