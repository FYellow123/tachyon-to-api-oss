//! What the window shows of the company's systems and the MCP server (KnowledgeStatus in api.ts).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Knowledge, Linked, McpClient, McpClients, Service};
use crate::problem::Problem;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Info,
    Warn,
    Error,
}

/// A connection to Confluence, Jira, Bitbucket, Backlog or SharePoint.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    /// No token (SharePoint: the user did not connect it).
    #[default]
    None,
    Checking,
    Connected,
    /// The server takes the token as anonymous: revoked, expired or wrong (SharePoint: its login
    /// session is not accepted, and the app could not log in again by itself).
    Invalid,
    /// The server could not be asked.
    Unreachable,
    /// A login window is open for it.
    Connecting,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub state: LinkState,
    /// Who the token belongs to (Connected).
    pub user: Option<String>,
    /// Why it is Unreachable, or why the last connect failed.
    pub error: Option<Problem>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmbState {
    /// Not asked yet (or switched off: it is not asked then).
    #[default]
    Unknown,
    Checking,
    /// The user can read at least one of its shares.
    Connected,
    Unreachable,
}

/// The file server: searched by file name from an index the app keeps (knowledge/smb.rs).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SmbStatus {
    /// [knowledge.smb] enabled: the user's switch (a click on its box in the diagram).
    pub enabled: bool,
    /// Its name, e.g. "fileserver".
    pub server: String,
    pub state: SmbState,
    /// Why it is Unreachable.
    pub error: Option<Problem>,
    /// Shares the user can read.
    pub shares: usize,
    /// Files in the index.
    pub files: u64,
    /// When the index was made (the oldest share's; seconds since 1970); None: there is none yet.
    pub indexed_at: Option<u64>,
    /// The index is being made or refreshed now, `progress` folders and files so far, of about
    /// `total` (what the index before held; 0: there was none, the end is not known).
    pub indexing: bool,
    pub progress: u64,
    pub total: u64,
}

/// The messages the Teams app keeps on this computer (knowledge/teams.rs).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TeamsStatus {
    /// [knowledge.teams] enabled: the user's switch (a click on its box in the diagram).
    pub enabled: bool,
    /// The Teams app has data on this computer.
    pub found: bool,
    /// The system does not let the app read it: the user has to allow it (macOS).
    pub blocked: bool,
    /// Chats there are; None: not read yet.
    pub chats: Option<usize>,
    /// Those of them the user left out.
    pub excluded: usize,
}

/// Confluence / Jira / Bitbucket / Backlog / SharePoint, the file server, Teams, and the MCP server that
/// searches them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct KnowledgeStatus {
    /// The MCP switch ([knowledge] mcp).
    pub mcp: bool,
    /// Each one's switch under the MCP switch ([knowledge.clients]).
    pub clients: McpClients,
    /// Kiro (the IDE or the CLI) is installed; the others: Status.clients.
    pub kiro: bool,
    /// The ones whose user config has the MCP server now.
    pub registered: Vec<McpClient>,
    pub confluence: Link,
    pub jira: Link,
    pub bitbucket: Link,
    pub backlog: Link,
    pub sharepoint: Link,
    pub smb: SmbStatus,
    pub teams: TeamsStatus,
    /// Bumped when the app changes [knowledge] itself (a connect, the switch): the settings page
    /// reloads it.
    pub revision: u64,
}

impl KnowledgeStatus {
    /// What it shows of the settings.
    pub fn follow(&mut self, cfg: &Knowledge) {
        self.mcp = cfg.mcp;
        self.clients = cfg.clients;
        self.smb.enabled = cfg.smb.enabled;
        self.teams.enabled = cfg.teams.enabled;
    }

    pub fn links(&self) -> [&Link; 5] {
        [&self.confluence, &self.jira, &self.bitbucket, &self.backlog, &self.sharepoint]
    }

    pub fn link(&mut self, linked: impl Into<Linked>) -> &mut Link {
        match linked.into() {
            Linked::Service(Service::Confluence) => &mut self.confluence,
            Linked::Service(Service::Jira) => &mut self.jira,
            Linked::Service(Service::Bitbucket) => &mut self.bitbucket,
            Linked::Service(Service::Backlog) => &mut self.backlog,
            Linked::SharePoint => &mut self.sharepoint,
        }
    }
}

/// Recent events kept for the window.
pub const MAX_NOTICES: usize = 50;

/// An event for "recent events"; the window words it from `key` and `args`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Notice {
    pub time: String,
    pub level: Level,
    pub key: String,
    pub args: BTreeMap<String, String>,
    /// What `{error}` in its text says, worded by the window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Problem>,
}

/// Add an event to the recent ones; the oldest go.
pub fn push_notice(notices: &mut Vec<Notice>, notice: Notice) {
    notices.push(notice);
    let excess = notices.len().saturating_sub(MAX_NOTICES);
    notices.drain(..excess);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_keep_the_last_ones() {
        let mut notices = Vec::new();
        for i in 0..MAX_NOTICES + 5 {
            push_notice(&mut notices, Notice { time: i.to_string(), level: Level::Info, key: "settings_saved".into(), args: BTreeMap::new(), error: None });
        }
        assert_eq!((notices.len(), notices[0].time.as_str()), (MAX_NOTICES, "5"));
    }
}
