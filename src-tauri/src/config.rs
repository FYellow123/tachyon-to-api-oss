//! Settings (config.toml in the app's config directory; every key optional, defaults below).

mod knowledge;
mod load;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::catalog::ModelAlias;
use crate::routing::Client;

pub use knowledge::{Knowledge, McpClients, SharePoint, Smb, SourceSettings, Teams};

/// The default model: the newest Sonnet.
pub const DEFAULT_MODEL: &str = "latest:CLAUDE_SONNET";

pub fn default_aliases() -> Vec<ModelAlias> {
    vec![
        ModelAlias::new("claude-opus-*", "latest:CLAUDE_OPUS"),
        ModelAlias::new("claude-sonnet-*", "latest:CLAUDE_SONNET"),
        ModelAlias::new("claude-haiku-*", "latest:CLAUDE_HAIKU"),
    ]
}

pub fn default_budget_thresholds() -> Vec<(i64, String)> {
    [(4000, "LIGHT"), (12000, "MEDIUM"), (24000, "HIGH"), (31999, "VERY_HIGH")]
        .into_iter()
        .map(|(below, effort)| (below, effort.to_string()))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub server: Server,
    pub tachyon: Tachyon,
    pub routing: Routing,
    pub login: Login,
    pub models: Models,
    pub effort: Effort,
    pub ui: Ui,
    pub debug: Debug,
    pub knowledge: Knowledge,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    pub host: String,
    pub port: u16,
    /// Non-empty: clients must send it as x-api-key or Authorization: Bearer.
    pub api_key: String,
}

impl Default for Server {
    fn default() -> Self {
        Self { host: "127.0.0.1".into(), port: 8787, api_key: String::new() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tachyon {
    pub base_url: String,
    pub workspace: String,
    /// Delete each request's Tachyon chat afterwards so the chat history stays clean.
    pub delete_sessions: bool,
    /// Keep a conversation's Tachyon chat from turn to turn and send it only what is new, so
    /// that the model reads the earlier messages from its cache (server/sessions.rs). Not for
    /// free models. Off: a new chat with the whole conversation for every request.
    pub reuse_sessions: bool,
    /// Send a new chat the client's system prompt and tools as a message of their own, ahead of
    /// the conversation: the cache then has them for the next new chat too. Costs each new chat
    /// one more exchange. Only with reuse_sessions, and for the Claude models.
    pub shared_prefix: bool,
    /// Tachyon rejects an empty list; "task" is the smallest set known to work.
    pub tool_namespaces: Vec<String>,
    /// Optional, e.g. "Asia/Tokyo"; empty = not sent.
    pub time_zone: String,
    pub timeout_seconds: f64,
    /// Chats created ahead of time (creating one takes 1-2 s); 0 = off.
    pub session_pool: u32,
    /// The section of Tachyon's chat list that holds every chat the app creates; empty = the
    /// default. Another name means another section: the old one stays as it is.
    pub section: String,
}

pub const SECTION: &str = "Tachyon to API";
/// What Tachyon's page lets a section's name be.
pub const SECTION_NAME_MAX: usize = 100;

impl Default for Tachyon {
    fn default() -> Self {
        Self {
            base_url: "https://gen-ai.mcd-tachyon.com".into(),
            workspace: "your_workspace".into(),
            delete_sessions: true,
            reuse_sessions: true,
            shared_prefix: true,
            tool_namespaces: vec!["task".into()],
            time_zone: String::new(),
            timeout_seconds: 600.0,
            session_pool: 2,
            section: SECTION.into(),
        }
    }
}

/// Which clients are routed through the proxy; the switches write it, so the next start
/// routes what was on when the app quit (off on the very first start).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Routing {
    /// The master switch: off pauses all routing, and the client switches are kept for when
    /// it is on again.
    pub enabled: bool,
    pub claude_code: bool,
    pub codex: bool,
    pub opencode: bool,
}

impl Default for Routing {
    fn default() -> Self {
        Self { enabled: true, claude_code: false, codex: false, opencode: false }
    }
}

impl Routing {
    /// The client's own switch.
    pub fn switch(&self, client: Client) -> bool {
        match client {
            Client::ClaudeCode => self.claude_code,
            Client::Codex => self.codex,
            Client::Opencode => self.opencode,
        }
    }

    pub fn set_switch(&mut self, client: Client, on: bool) {
        match client {
            Client::ClaudeCode => self.claude_code = on,
            Client::Codex => self.codex = on,
            Client::Opencode => self.opencode = on,
        }
    }

    /// Whether the client is to be routed: its switch is on and routing is not paused.
    pub fn wanted(&self, client: Client) -> bool {
        self.enabled && self.switch(client)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Login {
    /// How long the login window waits for the user.
    pub timeout_seconds: f64,
}

impl Default for Login {
    fn default() -> Self {
        Self { timeout_seconds: 300.0 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Models {
    /// A Tachyon model id or "latest:FAMILY"; used when nothing else matches.
    pub default: String,
    /// Checked in order (wildcards, case-insensitive) before Tachyon ids pass through.
    pub aliases: Vec<ModelAlias>,
    /// This computer's message capacities by Tachyon model id, in bytes (typed in or measured in
    /// the settings); they win over catalog/models.json (catalog/data.rs).
    pub capacity: BTreeMap<String, usize>,
}

impl Default for Models {
    fn default() -> Self {
        Self { default: DEFAULT_MODEL.into(), aliases: default_aliases(), capacity: BTreeMap::new() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BudgetThreshold {
    pub below: i64,
    pub effort: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Effort {
    /// Used when the client sends no effort or turns thinking off; also Claude Code's default
    /// effort (its effortLevel) while it is routed.
    pub default: String,
    /// When the model lacks the requested tier: "up" (like the web UI) or "down".
    pub rounding: String,
    /// thinking.budget_tokens -> effort: below the first matching `below`; above all = MAX.
    pub budget_thresholds: Vec<BudgetThreshold>,
}

impl Default for Effort {
    fn default() -> Self {
        Self {
            default: "HIGH".into(),
            rounding: "up".into(),
            budget_thresholds: default_budget_thresholds()
                .into_iter()
                .map(|(below, effort)| BudgetThreshold { below, effort })
                .collect(),
        }
    }
}

impl Effort {
    pub fn thresholds(&self) -> Vec<(i64, String)> {
        self.budget_thresholds.iter().map(|t| (t.below, t.effort.clone())).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ui {
    /// "auto" (follow the OS display language), "ja", "zh" or "en".
    pub language: String,
}

impl Default for Ui {
    fn default() -> Self {
        Self { language: "auto".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Debug {
    /// Keep each request's full prompt and the model's raw output (they contain user code).
    pub enabled: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read {path}: {source}")]
    Read { path: String, source: std::io::Error },
    #[error("{path}: {source}")]
    Parse { path: String, source: toml::de::Error },
    #[error("{0}")]
    Invalid(String),
}

#[cfg(test)]
mod tests;
