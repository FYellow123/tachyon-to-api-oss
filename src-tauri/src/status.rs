//! What the window and the tray show (Status in src/api.ts).

use std::collections::BTreeMap;

use serde::Serialize;

use crate::knowledge::{Linked, Service};
use crate::problem::Problem;
use crate::catalog::{display_name, latest_in_family, supported_efforts, usable};
use crate::clients::Clients;
use crate::config::{McpClients, Routing};
use crate::routing::{Client, McpClient};
use crate::update::UpdateState;

/// Recent events kept for the window.
pub const MAX_NOTICES: usize = 50;
/// Families offered as "latest" default models, newest version picked at the time of use.
const FAMILIES: [&str; 3] = ["CLAUDE_OPUS", "CLAUDE_SONNET", "CLAUDE_HAIKU"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Info,
    Warn,
    Error,
}

/// An event for "recent events"; the window words it from `key` and `args`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Notice {
    pub time: String,
    pub level: Level,
    pub key: &'static str,
    pub args: BTreeMap<&'static str, String>,
    /// What `{error}` in its text says, worded by the window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Problem>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LoginState {
    Checking,
    LoggingIn { visible: bool },
    LoggedIn { name: String, email: String },
    Failed { error: Problem },
    /// The user logged out; nothing logs in until they log in again.
    LoggedOut,
    /// The user closed the login window; nothing asks again until they log in (a start still
    /// logs in when that takes no input).
    Declined,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Ok,
    RoutingOff,
    Login,
    Error,
    /// The MCP switch is on and a company search token is not accepted any more.
    Knowledge,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Switches {
    pub claude_code: bool,
    pub codex: bool,
    pub opencode: bool,
}

impl Switches {
    /// One switch per client: on where `on` says so.
    pub fn of(on: impl Fn(Client) -> bool) -> Self {
        Self { claude_code: on(Client::ClaudeCode), codex: on(Client::Codex), opencode: on(Client::Opencode) }
    }

    pub fn get(self, client: Client) -> bool {
        match client {
            Client::ClaudeCode => self.claude_code,
            Client::Codex => self.codex,
            Client::Opencode => self.opencode,
        }
    }

    pub fn any(self) -> bool {
        Client::ALL.into_iter().any(|client| self.get(client))
    }
}

impl From<&Routing> for Switches {
    fn from(routing: &Routing) -> Self {
        Self::of(|client| routing.switch(client))
    }
}

/// A connection to Confluence, Jira, Bitbucket, Backlog or SharePoint.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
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

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Link {
    pub state: LinkState,
    /// Who the token belongs to (Connected).
    pub user: Option<String>,
    /// Why it is Unreachable, or why the last connect failed.
    pub error: Option<Problem>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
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
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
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
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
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
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelChoice {
    pub id: String,
    pub family: Option<String>,
    pub resolved: String,
    pub label: String,
    /// The effort tiers `resolved` takes (catalog/models.json); empty: it takes none.
    pub efforts: Vec<&'static str>,
}

impl Status {
    /// The Tachyon model the default model `id` means now; `id` itself when it is not a choice.
    pub fn resolved_model(&self, id: &str) -> String {
        self.model_choices.iter().find(|c| c.id == id).map_or_else(|| id.to_string(), |c| c.resolved.clone())
    }

    /// What the status shows of the settings.
    pub fn follow(&mut self, cfg: &crate::config::Config) {
        self.master = cfg.routing.enabled;
        self.switches = Switches::from(&cfg.routing);
        self.default_model.clone_from(&cfg.models.default);
        self.default_effort.clone_from(&cfg.effort.default);
        self.knowledge.mcp = cfg.knowledge.mcp;
        self.knowledge.clients = cfg.knowledge.clients;
        self.knowledge.smb.enabled = cfg.knowledge.smb.enabled;
        self.knowledge.teams.enabled = cfg.knowledge.teams.enabled;
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// Higher in every status sent out than in the one before (App::snapshot): statuses reach
    /// the window by two ways (the events, and what a command returns), in no order.
    pub seq: u64,
    pub language: &'static str,
    /// The running app's version.
    pub version: String,
    pub url: Option<String>,
    pub server_error: Option<Problem>,
    pub login: LoginState,
    /// The master switch ([routing] enabled): off = routing paused, `switches` kept.
    pub master: bool,
    pub switches: Switches,
    pub routed: Switches,
    /// Claude Code is to be routed, but this many sessions of it run that routing would move
    /// over to the proxy: it is routed once they have ended (app/switches.rs).
    pub waiting: Option<usize>,
    /// The clients that are routed and keep their own models, with their own login: only
    /// Tachyon's models are added to their lists (routing/claude.rs and codex.rs,
    /// keeps_its_models).
    pub own_models: Switches,
    pub blocked_by: Option<u16>,
    pub default_model: String,
    /// [effort] default, e.g. "HIGH".
    pub default_effort: String,
    pub model_choices: Vec<ModelChoice>,
    pub credit_error: Option<String>,
    pub quitting: Option<usize>,
    pub health: Health,
    pub notices: Vec<Notice>,
    pub update: UpdateState,
    /// How the clients are installed; installing / uninstalling them.
    pub clients: Clients,
    pub knowledge: KnowledgeStatus,
    pub trace: TraceStatus,
}

/// The trace log (trace.rs): on for this run only.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct TraceStatus {
    pub enabled: bool,
    /// The day's folder, while it is on.
    pub folder: Option<String>,
}

impl Status {
    pub fn new(language: &'static str, version: String) -> Self {
        Self {
            seq: 0,
            language,
            version,
            url: None,
            server_error: None,
            login: LoginState::Checking,
            master: true,
            switches: Switches::default(),
            routed: Switches::default(),
            waiting: None,
            own_models: Switches::default(),
            blocked_by: None,
            default_model: String::new(),
            default_effort: String::new(),
            model_choices: Vec::new(),
            credit_error: None,
            quitting: None,
            health: Health::RoutingOff,
            notices: Vec::new(),
            update: UpdateState::Off,
            clients: Clients::default(),
            knowledge: KnowledgeStatus::default(),
            trace: TraceStatus::default(),
        }
    }

    /// error > login > routing_off > knowledge > ok (the tray icon).
    pub fn compute_health(&self) -> Health {
        let routed = self.routed.any();
        let login_needed = match self.login {
            LoginState::Failed { .. } | LoginState::LoggingIn { visible: true } => true,
            // The user's own choice: a problem only while a client is routed (its requests fail).
            LoginState::LoggedOut | LoginState::Declined => routed,
            LoginState::Checking | LoginState::LoggingIn { visible: false } | LoginState::LoggedIn { .. } => false,
        };
        if self.server_error.is_some() || self.credit_error.is_some() {
            Health::Error
        } else if login_needed {
            Health::Login
        } else if !routed {
            Health::RoutingOff
        } else if self.knowledge.mcp && self.knowledge.links().iter().any(|l| l.state == LinkState::Invalid) {
            Health::Knowledge
        } else {
            Health::Ok
        }
    }

    pub fn push(&mut self, notice: Notice) {
        self.notices.push(notice);
        let excess = self.notices.len().saturating_sub(MAX_NOTICES);
        self.notices.drain(..excess);
    }
}

/// The default model choices: the newest of each family, then every chat model.
pub fn model_choices(models: &[String]) -> Vec<ModelChoice> {
    // Models catalog/models.json marks unusable are not offered.
    let models: Vec<String> = models.iter().filter(|m| usable(m)).cloned().collect();
    let models = models.as_slice();
    let latest = FAMILIES.iter().filter_map(|family| {
        let resolved = latest_in_family(family, models)?;
        Some(ModelChoice {
            id: format!("latest:{family}"),
            family: Some(family.to_string()),
            label: display_name(&resolved),
            efforts: supported_efforts(&resolved),
            resolved,
        })
    });
    let all = models.iter().map(|m| ModelChoice {
        id: m.clone(),
        family: None,
        resolved: m.clone(),
        label: display_name(m),
        efforts: supported_efforts(m),
    });
    latest.chain(all).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_order() {
        let mut status = Status::new("en", "0.1.0".into());
        assert_eq!(status.compute_health(), Health::RoutingOff);
        status.routed.opencode = true;
        assert_eq!(status.compute_health(), Health::Ok);
        // An invalid company search token counts while the MCP switch is on, below routing off.
        status.knowledge.jira.state = LinkState::Invalid;
        assert_eq!(status.compute_health(), Health::Ok);
        status.knowledge.mcp = true;
        assert_eq!(status.compute_health(), Health::Knowledge);
        status.knowledge.jira.state = LinkState::Unreachable;
        assert_eq!(status.compute_health(), Health::Ok);
        status.knowledge.jira.state = LinkState::Invalid;
        status.routed.opencode = false;
        assert_eq!(status.compute_health(), Health::RoutingOff);
        status.routed.opencode = true;
        status.knowledge.jira.state = LinkState::Connected;
        status.login = LoginState::LoggingIn { visible: false }; // a silent refresh is no problem
        assert_eq!(status.compute_health(), Health::Ok);
        status.login = LoginState::Failed { error: Problem::error("closed") };
        assert_eq!(status.compute_health(), Health::Login);
        // Not logging in is the user's choice: a problem only while a client is routed.
        for chosen in [LoginState::LoggedOut, LoginState::Declined] {
            status.login = chosen;
            assert_eq!(status.compute_health(), Health::Login);
            status.routed.opencode = false;
            assert_eq!(status.compute_health(), Health::RoutingOff);
            status.routed.opencode = true;
        }
        status.routed.opencode = false;
        status.login = LoginState::Failed { error: Problem::error("timed out") };
        assert_eq!(status.compute_health(), Health::Login);
        status.credit_error = Some("CREDIT_EXHAUSTED".into());
        assert_eq!(status.compute_health(), Health::Error);
    }

    #[test]
    fn notices_keep_the_last_ones() {
        let mut status = Status::new("en", "0.1.0".into());
        for i in 0..MAX_NOTICES + 5 {
            status.push(Notice { time: i.to_string(), level: Level::Info, key: "settings_saved", args: BTreeMap::new(), error: None });
        }
        assert_eq!(status.notices.len(), MAX_NOTICES);
        assert_eq!(status.notices[0].time, "5");
    }

    #[ignore = "needs the measured model data the open-source edition leaves out"]
    #[test]
    fn choices_put_the_families_first() {
        let models: Vec<String> = ["CLAUDE_OPUS_5_5", "CLAUDE_OPUS_6", "GPT_6_LUNA", "GPT_O4_MINI"].map(String::from).to_vec();
        let choices = model_choices(&models);
        let ids: Vec<&str> = choices.iter().map(|c| c.id.as_str()).collect();
        // GPT_O4_MINI: unusable in catalog/models.json
        assert_eq!(ids, ["latest:CLAUDE_OPUS", "CLAUDE_OPUS_5_5", "CLAUDE_OPUS_6", "GPT_6_LUNA"]);
        assert_eq!(choices[0].resolved, "CLAUDE_OPUS_6");
        assert_eq!(choices[0].family.as_deref(), Some("CLAUDE_OPUS"));
    }

    #[test]
    fn choices_say_which_efforts_their_model_takes() {
        let models: Vec<String> = ["CLAUDE_OPUS_6", "GEMINI_4_ARGON"].map(String::from).to_vec();
        let mut status = Status::new("en", "0.1.0".into());
        status.model_choices = model_choices(&models);
        let efforts = |id: &str| status.model_choices.iter().find(|c| c.id == id).unwrap().efforts.clone();
        assert_eq!(efforts("latest:CLAUDE_OPUS"), crate::catalog::EFFORTS);
        assert_eq!(efforts("GEMINI_4_ARGON"), ["LIGHT", "MEDIUM", "MAX"]);
        assert_eq!(status.resolved_model("latest:CLAUDE_OPUS"), "CLAUDE_OPUS_6");
        assert_eq!(status.resolved_model("GEMINI_4_ARGON"), "GEMINI_4_ARGON");
        assert_eq!(status.resolved_model("SET_BY_HAND"), "SET_BY_HAND"); // in config.toml, not offered now
    }
}
