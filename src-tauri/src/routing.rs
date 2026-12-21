//! Route Claude Code and OpenCode through the proxy, each on its own switch, and undo it.
//!
//! Only the keys we own are touched. The original file text is kept in a state file so that
//! - restore puts back the exact original bytes if nobody edited the file meanwhile, or
//!   reverts just our keys if Claude Code / OpenCode / the user changed something else;
//! - a run that was killed without restoring is undone by the watchdog or the next start.

mod claude;
mod entry;
mod files;
mod mcp;
mod opencode;
mod opencode_service;
mod router;
mod sessions;
#[cfg(test)]
mod test_support;

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) use claude::{claude_config_dir, claude_json};
pub use mcp::{McpClient, McpRegistry};
pub(crate) use opencode::xdg_config_home;
pub use router::Router;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Client {
    ClaudeCode,
    Opencode,
}

impl Client {
    pub const ALL: [Client; 2] = [Client::ClaudeCode, Client::Opencode];

    /// Its id in the window and the tray (as serialized).
    pub fn id(self) -> &'static str {
        match self {
            Client::ClaudeCode => "claude_code",
            Client::Opencode => "opencode",
        }
    }

    pub fn from_id(id: &str) -> Option<Client> {
        Client::ALL.into_iter().find(|c| c.id() == id)
    }

    /// Its name in logs.
    pub fn name(self) -> &'static str {
        match self {
            Client::ClaudeCode => "claude",
            Client::Opencode => "opencode",
        }
    }

    /// Its name for people (tray, notifications).
    pub fn label(self) -> &'static str {
        match self {
            Client::ClaudeCode => "Claude Code",
            Client::Opencode => "OpenCode",
        }
    }
}

/// What routed clients are pointed at.
#[derive(Debug, Clone)]
pub struct Target {
    /// The proxy, see proxy_url (the port actually bound).
    pub url: String,
    /// See client_key.
    pub key: String,
    /// [models] default, e.g. "latest:CLAUDE_OPUS" (OpenCode's default model).
    pub default_model: String,
    /// [effort] default, e.g. "HIGH" (Claude Code's default effort, see claude_effort).
    pub default_effort: String,
    /// Tachyon chat model ids.
    pub models: Vec<String>,
    /// Tachyon /models records by id, for the Claude Code picker's descriptions.
    pub info: HashMap<String, Value>,
    /// Language of those descriptions (the UI language).
    pub language: &'static str,
    /// What the clients are told about proxies (see claude::proxy_keys, opencode_service.rs).
    pub proxy: crate::net::ClientProxy,
}

/// What the user just changed in the app: those Claude Code keys are rewritten by
/// Router::refresh even when they no longer hold what we wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Force {
    pub model: bool,
    pub effort: bool,
}

impl Force {
    pub const NONE: Force = Force { model: false, effort: false };
    pub const MODEL: Force = Force { model: true, effort: false };
    pub const EFFORT: Force = Force { model: false, effort: true };
}

pub fn proxy_url(host: &str, port: u16) -> String {
    let host = if ["0.0.0.0", "::", ""].contains(&host) { "127.0.0.1" } else { host };
    format!("http://{host}:{port}")
}

pub fn client_key(api_key: &str) -> String {
    if api_key.is_empty() { "tachyon-proxy".into() } else { api_key.into() }
}

/// A folder an environment variable names (None: it is not set).
pub(crate) fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_and_key() {
        assert_eq!(proxy_url("0.0.0.0", 8788), "http://127.0.0.1:8788");
        assert_eq!(proxy_url("::", 8787), "http://127.0.0.1:8787");
        assert_eq!(proxy_url("localhost", 8787), "http://localhost:8787");
        assert_eq!(client_key(""), "tachyon-proxy");
        assert_eq!(client_key("secret"), "secret");
    }
}
