//! What the window and the tray show (Status in src/api.ts).

use serde::Serialize;

pub use app_shared::knowledge::{KnowledgeStatus, Level, LinkState, Notice};
use crate::problem::Problem;
use crate::catalog::{display_name, latest_in_family, supported_efforts, usable};
use crate::clients::Clients;
use crate::config::Routing;
use crate::routing::Client;
use crate::update::UpdateState;

/// Families offered as "latest" default models, newest version picked at the time of use.
const FAMILIES: [&str; 3] = ["CLAUDE_OPUS", "CLAUDE_SONNET", "CLAUDE_HAIKU"];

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
        self.knowledge.follow(&cfg.knowledge);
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
