//! Route Claude Code, Codex and OpenCode through the proxy, each on its own switch, and undo it.
//!
//! Only the keys we own are touched. The original file text is kept in a state file so that
//! - restore puts back the exact original bytes if nobody edited the file meanwhile, or
//!   reverts just our keys if the client or the user changed something else;
//! - a run that was killed without restoring is undone by the watchdog or the next start.

mod claude;
mod codex;
mod entry;
mod files;
mod formats;
mod login;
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
pub(crate) use codex::codex_home;
pub use codex::{codex_login, codex_models, codex_path_key, CodexLogin, CodexOwn};
pub use login::{claude_own, ClaudeOwn};
pub use mcp::{McpClient, McpRegistry};
pub(crate) use opencode::xdg_config_home;
pub use router::Router;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Client {
    ClaudeCode,
    Codex,
    Opencode,
}

impl Client {
    /// In the order the window and the tray show them.
    pub const ALL: [Client; 3] = [Client::ClaudeCode, Client::Codex, Client::Opencode];

    /// Its id in the window and the tray (as serialized).
    pub fn id(self) -> &'static str {
        match self {
            Client::ClaudeCode => "claude_code",
            Client::Codex => "codex",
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
            Client::Codex => "codex",
            Client::Opencode => "opencode",
        }
    }

    /// Its name for people (tray, notifications).
    pub fn label(self) -> &'static str {
        match self {
            Client::ClaudeCode => "Claude Code",
            Client::Codex => "Codex",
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
    /// [server] api_key itself (empty: none is asked for).
    pub api_key: String,
    /// [models] default, e.g. "latest:CLAUDE_OPUS" (OpenCode's default model).
    pub default_model: String,
    /// [effort] default, e.g. "HIGH" (Claude Code's and Codex's default effort).
    pub default_effort: String,
    /// Tachyon chat model ids.
    pub models: Vec<String>,
    /// Tachyon /models records by id, for the descriptions in the clients' lists.
    pub info: HashMap<String, Value>,
    /// Language of those descriptions (the UI language).
    pub language: &'static str,
    /// What the clients are told about proxies (see claude::proxy_keys, opencode_service.rs).
    pub proxy: crate::net::ClientProxy,
    /// What Claude Code has of its own outside settings.json (see claude::keeps_its_models).
    pub claude: ClaudeOwn,
    /// The same of Codex.
    pub codex: CodexOwn,
}

/// A routed Claude Code that keeps its own models (claude::keeps_its_models) sends this header
/// with every request, with the proxy's key (client_key): by it the proxy knows the requests
/// whose credential is Claude Code's own, and passes on the ones for the models that are not
/// Tachyon's (server/onward.rs). `Authorization` and `x-api-key` carry that credential then.
pub const ROUTE_HEADER: &str = "x-tachyon-proxy";

/// What a /model row of ours starts with in Claude Code and Codex, and a model of OpenCode's
/// provider.
pub const MODEL_PREFIX: &str = "tachyon/";

/// What the user just changed in the app: those keys of Claude Code and Codex are rewritten by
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
