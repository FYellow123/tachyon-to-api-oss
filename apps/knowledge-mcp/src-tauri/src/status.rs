//! What the window and the tray show (ui/src/api.ts; the parts Tachyon to API's status has too are
//! called the same).

use app_shared::clients::{Client, Installation};
use app_shared::knowledge::{KnowledgeStatus, LinkState, Notice};
use app_shared::problem::Problem;
use serde::Serialize;

use crate::update::UpdateState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Ok,
    /// The MCP switch is off: nothing is searched.
    McpOff,
    /// A system's token is not accepted any more.
    Knowledge,
    /// The app does not listen, or has no library.
    Error,
}

/// How a client is installed (empty: it is not).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Found {
    pub installations: Vec<Installation>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Clients {
    pub claude_code: Found,
    pub codex: Found,
    pub opencode: Found,
}

impl Clients {
    pub fn get(&self, client: Client) -> &Found {
        match client {
            Client::ClaudeCode => &self.claude_code,
            Client::Codex => &self.codex,
            Client::Opencode => &self.opencode,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// Higher in every status sent out than in the one before.
    pub seq: u64,
    pub language: &'static str,
    pub version: String,
    /// Where the MCP server listens.
    pub url: Option<String>,
    /// Why it does not, or why there is no search.
    pub server_error: Option<Problem>,
    /// Set while the app quits.
    pub quitting: Option<usize>,
    pub health: Health,
    pub notices: Vec<Notice>,
    pub update: UpdateState,
    pub clients: Clients,
    pub knowledge: KnowledgeStatus,
}

impl Status {
    pub fn new(language: &'static str, version: String) -> Self {
        Self {
            seq: 0,
            language,
            version,
            url: None,
            server_error: None,
            quitting: None,
            health: Health::McpOff,
            notices: Vec::new(),
            update: UpdateState::Off,
            clients: Clients::default(),
            knowledge: KnowledgeStatus::default(),
        }
    }

    /// error > mcp_off > knowledge > ok.
    pub fn compute_health(&self) -> Health {
        if self.server_error.is_some() {
            Health::Error
        } else if !self.knowledge.mcp {
            Health::McpOff
        } else if self.knowledge.links().iter().any(|link| link.state == LinkState::Invalid) {
            Health::Knowledge
        } else {
            Health::Ok
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_order() {
        let mut status = Status::new("en", "1.0.0".into());
        assert_eq!(status.compute_health(), Health::McpOff);
        status.knowledge.jira.state = LinkState::Invalid;
        assert_eq!(status.compute_health(), Health::McpOff); // nobody searches: no matter
        status.knowledge.mcp = true;
        assert_eq!(status.compute_health(), Health::Knowledge);
        status.knowledge.jira.state = LinkState::Unreachable;
        assert_eq!(status.compute_health(), Health::Ok);
        status.server_error = Some(Problem::error("x"));
        assert_eq!(status.compute_health(), Health::Error);
    }
}
