//! The app's MCP server (server/mcp.rs) in the clients' user configs, while the MCP switch is on
//! — also when the app is not running (the user chose this over following the routing, 2026-11-05):
//! - Claude Code: `mcpServers.tachyon-to-api` in .claude.json (where `claude mcp add -s user`
//!   writes), and `mcp__tachyon-to-api` in settings.json's permissions.allow, so its read-only
//!   tools run without asking. A second rule there lets it read the folder of the files the
//!   `read` tool hands over (knowledge/originals.rs): it asks before reading outside the
//!   project, and refuses when nobody is there to ask (`claude -p`).
//! - Codex: `mcp_servers.tachyon-to-api` in its config.toml, its tools approved.
//! - OpenCode: `mcp.servers.tachyon-to-api` in its global config. It reads that folder without
//!   asking (2.4.3, `opencode run`), so it gets no rule.
//! - Kiro (the IDE and the CLI share ~/.kiro/settings/mcp.json): `mcpServers.tachyon-to-api`,
//!   its tools auto-approved. Kiro is no client of the routing (its agent uses the Kiro account's
//!   models); it only gets the search (the user's choice, 2026-11-16).
//!
//! Which of the four get it is the user's: a switch each, under the MCP switch (McpClient).
//!
//! Files are only written when something changes; the rest of each file is kept (the JSONC
//! comments of an OpenCode config are lost on a write, as with routing; Codex's TOML keeps its own).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::claude::{claude_config_dir, claude_json, claude_settings_in};
use super::codex::{self, codex_home};
use super::files::{absent, get, read, set, write};
use super::formats::Format;
use super::opencode::{opencode_config_dir, opencode_config_in};
use super::Client;
use crate::problem::Problem;
use crate::server::MCP_SERVER_NAME;

/// OpenCode gives an MCP request 5 seconds by default; reading a big PDF takes longer.
const OPENCODE_TIMEOUT_MS: u64 = 150_000;

/// The same for Codex (its default is a minute).
const CODEX_TIMEOUT_SECONDS: u64 = 150;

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

pub struct McpRegistry {
    claude_json: PathBuf,
    claude_settings: PathBuf,
    codex_config: PathBuf,
    opencode_dir: PathBuf,
    kiro_json: PathBuf,
    /// The folder of the files the `read` tool hands over, which the clients are let read.
    originals: Option<PathBuf>,
}

impl McpRegistry {
    pub fn new(claude_json: PathBuf, claude_settings: PathBuf, codex_config: PathBuf, opencode_dir: PathBuf, kiro_json: PathBuf) -> Self {
        Self { claude_json, claude_settings, codex_config, opencode_dir, kiro_json, originals: None }
    }

    /// The clients may read `originals` without asking, while the server is registered.
    pub fn reading(self, originals: PathBuf) -> Self {
        Self { originals: Some(originals), ..self }
    }

    /// The user's real configs (None if the home directory is unknown). Claude Code keeps its
    /// MCP servers in .claude.json: in $CLAUDE_CONFIG_DIR when that is set, else in the home folder.
    pub fn for_user() -> Option<Self> {
        let kiro_json = kiro_dir()?.join("settings").join("mcp.json");
        Some(Self::new(claude_json()?, claude_settings_in(&claude_config_dir()?), codex::config_in(&codex_home()?), opencode_config_dir()?, kiro_json))
    }

    /// Add or update the entry for the proxy at `url`; true when a file changed.
    pub fn register(&self, client: impl Into<McpClient>, url: &str, key: Option<&str>) -> Result<bool, Problem> {
        let endpoint = format!("{url}/mcp");
        let headers = key.map(|k| json!({"Authorization": format!("Bearer {k}")}));
        match client.into() {
            McpClient::Kiro => self.register_kiro(url, key),
            McpClient::ClaudeCode => {
                let mut entry = json!({"type": "http", "url": endpoint});
                if let Some(headers) = headers {
                    entry["headers"] = headers;
                }
                let server = edit(&self.claude_json, &claude_server(), |data, key| set(data, key, &entry))?;
                let rules = self.claude_rules();
                let allowed = edit(&self.claude_settings, ALLOW, |data, _| allow(data, &rules, true))?;
                Ok(server || allowed)
            }
            McpClient::Codex => {
                let entry = codex::mcp_entry(&endpoint, key, CODEX_TIMEOUT_SECONDS);
                edit(&self.codex_config, &codex_server(), |data, key| set(data, key, &entry))
            }
            McpClient::Opencode => {
                let mut entry = json!({"type": "remote", "url": endpoint, "oauth": false, "timeout": {"execution": OPENCODE_TIMEOUT_MS}});
                if let Some(headers) = headers {
                    entry["headers"] = headers;
                }
                let path = opencode_config_in(&self.opencode_dir);
                edit(&path, &opencode_server(), |data, key| set(data, key, &entry))
            }
        }
    }

    /// Remove what register added; true when a file changed.
    pub fn unregister(&self, client: impl Into<McpClient>) -> Result<bool, Problem> {
        match client.into() {
            McpClient::Kiro => self.unregister_kiro(),
            McpClient::ClaudeCode => {
                let server = edit(&self.claude_json, &claude_server(), |data, key| set(data, key, &absent()))?;
                let rules = self.claude_rules();
                let allowed = edit(&self.claude_settings, ALLOW, |data, _| allow(data, &rules, false))?;
                Ok(server || allowed)
            }
            McpClient::Codex => edit(&self.codex_config, &codex_server(), |data, key| set(data, key, &absent())),
            McpClient::Opencode => {
                let path = opencode_config_in(&self.opencode_dir);
                edit(&path, &opencode_server(), |data, key| set(data, key, &absent()))
            }
        }
    }
}

impl McpRegistry {
    /// Claude Code's rules: the server's tools, and reading the files its `read` tool hands over.
    fn claude_rules(&self) -> Vec<String> {
        let tools = format!("mcp__{MCP_SERVER_NAME}");
        std::iter::once(tools).chain(self.originals.as_deref().map(claude_read_rule)).collect()
    }

    /// Kiro's entry for the proxy at `url`; true when the file changed. What Kiro's own MCP panel
    /// writes into the entry ("disabled", "disabledTools", a narrower "autoApprove") is kept.
    pub fn register_kiro(&self, url: &str, key: Option<&str>) -> Result<bool, Problem> {
        edit(&self.kiro_json, &claude_server(), |data, dotted| {
            let mut entry = match get(data, dotted) {
                Value::Object(entry) if !entry.contains_key("__absent__") => entry,
                _ => Map::new(),
            };
            entry.insert("url".into(), json!(format!("{url}/mcp")));
            entry.entry("autoApprove").or_insert_with(|| json!(["*"]));
            match key {
                Some(key) => entry.insert("headers".into(), json!({"Authorization": format!("Bearer {key}")})),
                None => entry.shift_remove("headers"),
            };
            set(data, dotted, &Value::Object(entry));
        })
    }

    /// Take Kiro's entry out; true when the file changed.
    pub fn unregister_kiro(&self) -> Result<bool, Problem> {
        edit(&self.kiro_json, &claude_server(), |data, key| set(data, key, &absent()))
    }
}

/// Kiro's user folder: ~/.kiro (debug builds: $TACHYON_KIRO_HOME instead, for tests).
fn kiro_dir() -> Option<PathBuf> {
    let test = super::env_dir("TACHYON_KIRO_HOME").filter(|_| cfg!(debug_assertions));
    test.or_else(|| Some(std::env::home_dir()?.join(".kiro")))
}

/// The keys the registry sets: the server's entry in .claude.json (and, the same key, in Kiro's
/// mcp.json) and in OpenCode's config, and the permission in Claude Code's settings.json.
fn claude_server() -> String {
    format!("mcpServers.{MCP_SERVER_NAME}")
}

fn codex_server() -> String {
    format!("mcp_servers.{MCP_SERVER_NAME}")
}

fn opencode_server() -> String {
    format!("mcp.servers.{MCP_SERVER_NAME}")
}

const ALLOW: &str = "permissions.allow";

/// Change the dotted `key` of a config file; written only if that changed it (a missing file
/// stays missing unless something is added).
fn edit(path: &Path, key: &str, change: impl FnOnce(&mut Map<String, Value>, &str)) -> Result<bool, Problem> {
    let text = read(path).map_err(|e| Problem::new("file.read").arg("path", path.display()).because(e))?;
    let format = Format::of(path);
    let mut data = match &text {
        Some(text) => format.loads(text).map_err(|e| Problem::new("file.parse").arg("path", path.display()).within(e))?,
        None => Map::new(),
    };
    // Only the key is looked at: .claude.json is large, and read on every check.
    let before = get(&data, key);
    change(&mut data, key);
    if get(&data, key) == before {
        return Ok(false);
    }
    write(path, &format.dumps(text.as_deref(), &data)).map_err(|e| Problem::new("file.write").arg("path", path.display()).because(e))?;
    Ok(true)
}

/// Claude Code's rule for reading what is in `dir`: an absolute path starts with "//" there, a
/// Windows drive is its first part ("//c/Users/…"; the form with the drive's colon and
/// backslashes does not match: tried on 2.1.333).
fn claude_read_rule(dir: &Path) -> String {
    let path = dir.to_string_lossy().replace('\\', "/");
    let path = match path.split_once(":/") {
        Some((drive, rest)) if drive.len() == 1 => format!("{}/{rest}", drive.to_ascii_lowercase()),
        _ => path.trim_start_matches('/').to_string(),
    };
    format!("Read(//{}/**)", path.trim_end_matches('/'))
}

/// Put Claude Code's `rules` in permissions.allow, or take them out.
fn allow(data: &mut Map<String, Value>, rules: &[String], on: bool) {
    let before = get(data, ALLOW).as_array().cloned().unwrap_or_default();
    let mut list = before.clone();
    for rule in rules.iter().map(|rule| json!(rule)) {
        match (on, list.contains(&rule)) {
            (true, false) => list.push(rule),
            (false, true) => list.retain(|r| *r != rule),
            _ => {}
        }
    }
    if list != before {
        set(data, ALLOW, &if list.is_empty() { absent() } else { Value::Array(list) });
    }
}

#[cfg(test)]
mod tests;
