//! The company's systems the knowledge library searches (crates/knowledge), as the apps and the
//! library both know them: their ids, the settings about them, and what the window shows of them.

pub mod abi;
pub mod originals;
pub mod protocol;
#[cfg(feature = "host")]
pub mod remote;
mod settings;
mod status;

use serde::{Deserialize, Serialize};

use crate::clients::Client;

pub use settings::*;
pub use status::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Service {
    Confluence,
    Jira,
    Bitbucket,
    Backlog,
}

impl Service {
    pub fn id(self) -> &'static str {
        match self {
            Service::Confluence => "confluence",
            Service::Jira => "jira",
            Service::Bitbucket => "bitbucket",
            Service::Backlog => "backlog",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Service::Confluence => "Confluence",
            Service::Jira => "Jira",
            Service::Bitbucket => "Bitbucket",
            Service::Backlog => "Backlog",
        }
    }

    pub fn settings(self, cfg: &Knowledge) -> &SourceSettings {
        match self {
            Service::Confluence => &cfg.confluence,
            Service::Jira => &cfg.jira,
            Service::Bitbucket => &cfg.bitbucket,
            Service::Backlog => &cfg.backlog,
        }
    }

    pub fn settings_mut(self, cfg: &mut Knowledge) -> &mut SourceSettings {
        match self {
            Service::Confluence => &mut cfg.confluence,
            Service::Jira => &mut cfg.jira,
            Service::Bitbucket => &mut cfg.bitbucket,
            Service::Backlog => &mut cfg.backlog,
        }
    }

    /// The login page, relative to the service's url (Backlog sends a logged-out user from its
    /// dashboard to its login page, and back).
    pub fn login_path(self) -> &'static str {
        match self {
            Service::Confluence => "/login.action",
            Service::Jira => "/login.jsp",
            Service::Bitbucket => "/login",
            Service::Backlog => "/dashboard",
        }
    }
}

/// What the user connects by logging in, with a state of its own in the window (status::Link): a
/// service (the app then keeps a token) or SharePoint (the app keeps the login session).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Linked {
    Service(Service),
    SharePoint,
}

impl Linked {
    pub const ALL: [Linked; 5] = [
        Linked::Service(Service::Confluence),
        Linked::Service(Service::Jira),
        Linked::Service(Service::Bitbucket),
        Linked::Service(Service::Backlog),
        Linked::SharePoint,
    ];

    pub fn id(self) -> &'static str {
        Source::from(self).id()
    }

    pub fn label(self) -> &'static str {
        Source::from(self).label()
    }

    /// The user connected it: there is a token, or SharePoint's login was made.
    pub fn connected(self, cfg: &Knowledge) -> bool {
        match self {
            Linked::Service(service) => !service.settings(cfg).token.is_empty(),
            Linked::SharePoint => cfg.sharepoint.connected,
        }
    }

    /// Where it is served.
    pub fn url(self, cfg: &Knowledge) -> &str {
        match self {
            Linked::Service(service) => &service.settings(cfg).url,
            Linked::SharePoint => &cfg.sharepoint.url,
        }
    }

    /// The page its login window opens, relative to its url.
    pub fn login_path(self) -> &'static str {
        match self {
            Linked::Service(service) => service.login_path(),
            // The page a login window opens: SharePoint's start page, which every user may see.
            Linked::SharePoint => "/_layouts/15/sharepoint.aspx",
        }
    }
}

impl From<Service> for Linked {
    fn from(service: Service) -> Self {
        Linked::Service(service)
    }
}

impl From<Linked> for Source {
    fn from(linked: Linked) -> Self {
        match linked {
            Linked::Service(service) => Source::Service(service),
            Linked::SharePoint => Source::SharePoint,
        }
    }
}

/// As its id: "jira", "sharepoint".
impl Serialize for Linked {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for Linked {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Linked::ALL.into_iter().find(|l| l.id() == id).ok_or_else(|| serde::de::Error::custom(format!("unknown system {id:?}")))
    }
}

/// What a search asks and a read reads from: one of the services with a token, SharePoint (the
/// login session), the file server (which takes the user's own account: no token, no login), or the
/// messages the Teams app keeps on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Service(Service),
    SharePoint,
    Smb,
    Teams,
}

impl Source {
    pub const ALL: [Source; 7] = [
        Source::Service(Service::Confluence),
        Source::Service(Service::Jira),
        Source::Service(Service::Bitbucket),
        Source::Service(Service::Backlog),
        Source::SharePoint,
        Source::Smb,
        Source::Teams,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Source::Service(service) => service.id(),
            Source::SharePoint => "sharepoint",
            Source::Smb => "smb",
            Source::Teams => "teams",
        }
    }

    pub fn from_id(id: &str) -> Option<Source> {
        Source::ALL.into_iter().find(|s| s.id() == id.trim().to_ascii_lowercase())
    }

    pub fn label(self) -> &'static str {
        match self {
            Source::Service(service) => service.label(),
            Source::SharePoint => "SharePoint",
            Source::Smb => "File server",
            Source::Teams => "Teams",
        }
    }
}

impl From<Service> for Source {
    fn from(service: Service) -> Self {
        Source::Service(service)
    }
}

/// As its id: "jira", "smb".
impl Serialize for Source {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for Source {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Source::from_id(&id).ok_or_else(|| serde::de::Error::custom(format!("unknown system {id:?}")))
    }
}

/// What a search or read tells about one system it talks to (server/mcp.rs): the window runs a dot
/// to the system and back, and a failure gets the system checked again (a revoked token often
/// looks like something else: Atlassian takes it as anonymous, and reading then finds nothing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Talk {
    Start,
    Done,
    /// Done with an error, or given up.
    Failed,
}

/// What the MCP server is registered in: the three clients, and Kiro. Each has a switch of its own
/// under the MCP switch ([knowledge.clients]; the user's choice, 2026-11-27).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpClient {
    ClaudeCode,
    Codex,
    Opencode,
    Kiro,
}

impl McpClient {
    pub const ALL: [McpClient; 4] = [McpClient::ClaudeCode, McpClient::Codex, McpClient::Opencode, McpClient::Kiro];

    /// Its id in the window (as serialized).
    pub fn id(self) -> &'static str {
        match self {
            McpClient::ClaudeCode => Client::ClaudeCode.id(),
            McpClient::Codex => Client::Codex.id(),
            McpClient::Opencode => Client::Opencode.id(),
            McpClient::Kiro => "kiro",
        }
    }

    /// Its name in logs.
    pub fn name(self) -> &'static str {
        match self {
            McpClient::ClaudeCode => Client::ClaudeCode.name(),
            McpClient::Codex => Client::Codex.name(),
            McpClient::Opencode => Client::Opencode.name(),
            McpClient::Kiro => "Kiro",
        }
    }

    /// The client of the routing it is; None: Kiro.
    pub fn client(self) -> Option<Client> {
        match self {
            McpClient::ClaudeCode => Some(Client::ClaudeCode),
            McpClient::Codex => Some(Client::Codex),
            McpClient::Opencode => Some(Client::Opencode),
            McpClient::Kiro => None,
        }
    }
}

impl From<Client> for McpClient {
    fn from(client: Client) -> Self {
        match client {
            Client::ClaudeCode => McpClient::ClaudeCode,
            Client::Codex => McpClient::Codex,
            Client::Opencode => McpClient::Opencode,
        }
    }
}

/// An MCP tool call starting or stopping to talk to one of the company's systems: the window's
/// diagram runs a dot from the client to the system and back.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeCall {
    pub client: String, // requests::client_of the caller's User-Agent
    pub service: Source, // serialized as its id: "jira", "smb"
    pub done: bool, // false: it starts; true: that system answered, failed or was given up
    pub failed: bool, // done with an error, or given up: the app checks the token again
}
