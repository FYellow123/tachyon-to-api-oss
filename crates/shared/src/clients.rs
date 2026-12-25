//! The clients (Claude Code, Codex, OpenCode): where their config files are (said here only), and
//! whether and how they are installed on this computer (detect.rs).

pub mod codex;
pub mod detect;
mod places;
#[cfg(windows)]
pub mod registry;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use detect::{data_paths, detect, kiro_installed};
pub use places::Places;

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

/// A folder an environment variable names (None: it is not set).
pub fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Claude Code's config folder: $CLAUDE_CONFIG_DIR, or ~/.claude.
pub fn claude_config_dir() -> Option<PathBuf> {
    env_dir("CLAUDE_CONFIG_DIR").or_else(|| Some(std::env::home_dir()?.join(".claude")))
}

/// Claude Code's .claude.json (its MCP servers, what it remembers of projects): in
/// $CLAUDE_CONFIG_DIR when that is set, else in the home folder.
pub fn claude_json() -> Option<PathBuf> {
    let dir = env_dir("CLAUDE_CONFIG_DIR").or_else(std::env::home_dir)?;
    Some(dir.join(".claude.json"))
}

pub fn claude_settings_in(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

/// Codex's folder: $CODEX_HOME, or ~/.codex.
pub fn codex_home() -> Option<PathBuf> {
    env_dir("CODEX_HOME").or_else(|| Some(std::env::home_dir()?.join(".codex")))
}

pub fn codex_config_in(dir: &Path) -> PathBuf {
    dir.join("config.toml")
}

const OPENCODE_FILES: [&str; 3] = ["opencode.jsonc", "opencode.json", "config.json"];

/// $XDG_CONFIG_HOME, or ~/.config (on macOS and Windows too).
pub fn xdg_config_home() -> Option<PathBuf> {
    env_dir("XDG_CONFIG_HOME").or_else(|| Some(std::env::home_dir()?.join(".config")))
}

/// OpenCode's config folder: opencode/ in the XDG config folder.
pub fn opencode_config_dir() -> Option<PathBuf> {
    Some(xdg_config_home()?.join("opencode"))
}

/// The config file OpenCode already has, else opencode.jsonc.
pub fn opencode_config_in(dir: &Path) -> PathBuf {
    OPENCODE_FILES
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.exists())
        .unwrap_or_else(|| dir.join(OPENCODE_FILES[0]))
}

/// How a client is installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Claude Code's native install (~/.local/bin + ~/.local/share/claude), and Codex's
    /// standalone one (codex.rs): the app installs them.
    Native,
    /// The OpenCode desktop app, and OpenAI's with Codex in it: the app installs them.
    Desktop,
    Npm,
    Winget,
    Homebrew,
    Scoop,
    Chocolatey,
    /// OpenCode's install script (~/.opencode/bin).
    Script,
    /// Claude Code's or Codex's extension in an editor (VS Code, Cursor, ...).
    Extension,
    /// Found on PATH, origin unknown.
    Other,
}

/// One way the client is installed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Installation {
    pub kind: Kind,
    /// The program, or the folder it is installed in.
    pub path: String,
    pub version: Option<String>,
    /// Extension: the editor ("VS Code", "Cursor", ...).
    pub editor: Option<String>,
    /// The app uninstalls it itself (native installs and desktop apps).
    pub removable: bool,
    /// What uninstalling it deletes (removable ones).
    pub removes: Vec<String>,
    /// The command that uninstalls one of the others, when there is one.
    pub command: Option<String>,
    /// Windows desktop app: the silent uninstaller's command line, and its registry key.
    #[serde(skip)]
    pub uninstaller: Option<String>,
    #[serde(skip)]
    pub key: Option<String>,
}

impl Installation {
    pub fn new(kind: Kind, path: &Path) -> Self {
        Self {
            kind,
            path: path.display().to_string(),
            version: None,
            editor: None,
            removable: matches!(kind, Kind::Native | Kind::Desktop),
            removes: Vec::new(),
            command: None,
            uninstaller: None,
            key: None,
        }
    }
}
