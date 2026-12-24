//! The [knowledge] settings: the MCP switch, each service's url and token, SharePoint, the file
//! server, and Teams.

use serde::{Deserialize, Serialize};

use crate::routing::McpClient;

/// Confluence, Jira, Bitbucket, Backlog, SharePoint, the file server and Teams, searched through the app's
/// MCP server (see knowledge.rs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Knowledge {
    /// The MCP switch: registered in Claude Code's, OpenCode's and Kiro's user configs while on (also
    /// while the app is not running); its own command changes it, like the routing switches.
    pub mcp: bool,
    /// Which of the three it is registered in while the MCP switch is on.
    pub clients: McpClients,
    pub confluence: SourceSettings,
    pub jira: SourceSettings,
    pub bitbucket: SourceSettings,
    pub backlog: SourceSettings,
    pub sharepoint: SharePoint,
    pub smb: Smb,
    pub teams: Teams,
}

/// A switch for each of Claude Code, Codex, OpenCode and Kiro: the search is registered in it while the MCP
/// switch is on too (a click on its box in the MCP page's diagram; kept while the MCP switch is
/// off, like the routing switches under the master switch).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpClients {
    pub claude_code: bool,
    pub codex: bool,
    pub opencode: bool,
    pub kiro: bool,
}

impl Default for McpClients {
    fn default() -> Self {
        Self { claude_code: true, codex: true, opencode: true, kiro: true }
    }
}

impl McpClients {
    pub fn get(self, client: McpClient) -> bool {
        match client {
            McpClient::ClaudeCode => self.claude_code,
            McpClient::Codex => self.codex,
            McpClient::Opencode => self.opencode,
            McpClient::Kiro => self.kiro,
        }
    }

    pub fn set(&mut self, client: McpClient, on: bool) {
        match client {
            McpClient::ClaudeCode => self.claude_code = on,
            McpClient::Codex => self.codex = on,
            McpClient::Opencode => self.opencode = on,
            McpClient::Kiro => self.kiro = on,
        }
    }
}

/// SharePoint Online (and the OneDrive files its search finds), searched and read with the login
/// session of the app's own login window (knowledge/sharepoint.rs). It has no token to keep: the
/// session's cookies stay in memory, and the hidden window gets them anew when they are needed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SharePoint {
    /// Where it is served, e.g. "https://contoso.sharepoint.com"; empty = the default.
    pub url: String,
    /// The user connected it (a login in the window that worked): it is searched, and logged in to
    /// again by itself. A connect switches it on; the settings page can only switch it off.
    pub connected: bool,
}

pub const SHAREPOINT_URL: &str = "https://contoso.sharepoint.com";

impl Default for SharePoint {
    fn default() -> Self {
        Self { url: SHAREPOINT_URL.into(), connected: false }
    }
}

/// The file server, searched by file name (knowledge/smb.rs). There is nothing to connect: it is
/// read with the user's own account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Smb {
    /// Searched while the MCP switch is on; its own command changes it (the diagram on the status
    /// page), like the MCP switch.
    pub enabled: bool,
    /// The server's name, as in \\fileserver\share; empty = the default.
    pub server: String,
}

pub const SMB_SERVER: &str = "fileserver";

impl Default for Smb {
    fn default() -> Self {
        Self { enabled: true, server: SMB_SERVER.into() }
    }
}

/// The messages the Teams app keeps on this computer (knowledge/teams.rs). Off until the user
/// switches it on: they are people's conversations, and what is found goes to the model's service.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Teams {
    /// Searched while the MCP switch is on; its own command changes it (the diagram on the MCP page).
    pub enabled: bool,
    /// What the user left out: a chat (its id), a team's channels ("team:<id>") or a whole kind
    /// ("kind:one_to_one"), also those that come later. The nearest level counts: a chat's own,
    /// then its team's, then its kind's. Its own command changes both lists.
    pub excluded: Vec<String>,
    /// What is searched although a level above it is left out.
    pub included: Vec<String>,
}

impl Teams {
    /// Left out: `levels` are what has the chat in it, itself first.
    pub fn out(&self, levels: &[&str]) -> bool {
        let has = |list: &[String], level: &str| list.iter().any(|l| l == level);
        levels.iter().find_map(|level| if has(&self.included, level) { Some(false) } else { has(&self.excluded, level).then_some(true) }).unwrap_or(false)
    }

    /// Leave `level` out or take it back in, with everything `below` it; `above`: the levels it is in.
    pub fn choose(&mut self, level: &str, above: &[&str], below: &[String], out: bool) {
        for list in [&mut self.excluded, &mut self.included] {
            list.retain(|l| l != level && !below.contains(l));
        }
        if self.out(above) != out {
            (if out { &mut self.excluded } else { &mut self.included }).push(level.into());
        }
    }
}

pub const CONFLUENCE_URL: &str = "https://atlassian.example.com/wiki";
pub const JIRA_URL: &str = "https://atlassian.example.com/jira";
pub const BITBUCKET_URL: &str = "https://atlassian.example.com/bitbucket";
pub const BACKLOG_URL: &str = "https://example.backlog.com";

impl Default for Knowledge {
    fn default() -> Self {
        let service = |url: &str| SourceSettings { url: url.into(), ..SourceSettings::default() };
        Self {
            mcp: false,
            clients: McpClients::default(),
            confluence: service(CONFLUENCE_URL),
            jira: service(JIRA_URL),
            bitbucket: service(BITBUCKET_URL),
            backlog: service(BACKLOG_URL),
            sharepoint: SharePoint::default(),
            smb: Smb::default(),
            teams: Teams::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceSettings {
    /// Where it is served, e.g. "https://atlassian.example.com/wiki"; empty = the default.
    pub url: String,
    /// A personal access token (Bitbucket: an HTTP access token; Backlog: an API key); empty = not
    /// connected.
    pub token: String,
    /// The id of a token the app created after a login: revoked when the app creates the next
    /// one. Empty when there is none (a token typed in is never revoked).
    pub token_id: String,
}
