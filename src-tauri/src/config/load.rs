//! Reading and writing config.toml: settings are normalized (trimmed, upper or lower case, the
//! defaults for empty values) and then validated, from the file and from the window alike.

use std::path::Path;

use super::knowledge::{Knowledge, SHAREPOINT_URL, SMB_SERVER};
use super::{Config, ConfigError, SECTION, SECTION_NAME_MAX};
use crate::catalog::data::{MAX_CAPACITY, MIN_CAPACITY};
use crate::catalog::EFFORTS;

/// The longest a timeout can be set to (a day).
const MAX_TIMEOUT_SECONDS: f64 = 86_400.0;

impl Config {
    /// Load the file if it exists (a missing file means all defaults).
    pub fn load(path: &Path) -> Result<Config, ConfigError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(source) => return Err(ConfigError::Read { path: path.display().to_string(), source }),
        };
        Config::parse(&text).map_err(|e| match e {
            ConfigError::Parse { source, .. } => ConfigError::Parse { path: path.display().to_string(), source },
            other => other,
        })
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).expect("settings serialize");
        crate::atomic::write(path, text.as_bytes()) // never half written: an empty file reads as all defaults
    }

    pub fn parse(text: &str) -> Result<Config, ConfigError> {
        let mut cfg: Config = toml::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|source| ConfigError::Parse { path: String::new(), source })?;
        cfg.normalize();
        cfg.validate()?;
        Ok(cfg)
    }

    /// Settings from the window: normalized and validated like a file.
    pub fn checked(mut self) -> Result<Config, ConfigError> {
        self.normalize();
        self.validate()?;
        Ok(self)
    }

    fn normalize(&mut self) {
        self.tachyon.base_url = self.tachyon.base_url.trim_end_matches('/').to_string();
        self.tachyon.section = self.tachyon.section.trim().to_string();
        if self.tachyon.section.is_empty() {
            self.tachyon.section = SECTION.into();
        }
        self.effort.default = self.effort.default.to_uppercase();
        self.effort.rounding = self.effort.rounding.to_lowercase();
        for t in &mut self.effort.budget_thresholds {
            t.effort = t.effort.to_uppercase();
        }
        self.ui.language = self.ui.language.to_lowercase();
        let defaults = Knowledge::default();
        for (service, default) in [
            (&mut self.knowledge.confluence, &defaults.confluence),
            (&mut self.knowledge.jira, &defaults.jira),
            (&mut self.knowledge.bitbucket, &defaults.bitbucket),
            (&mut self.knowledge.backlog, &defaults.backlog),
        ] {
            service.url = service.url.trim().trim_end_matches('/').to_string();
            if service.url.is_empty() {
                service.url.clone_from(&default.url);
            }
            service.token = service.token.trim().to_string();
            service.token_id = service.token_id.trim().to_string();
        }
        let sharepoint = &mut self.knowledge.sharepoint;
        sharepoint.url = sharepoint.url.trim().trim_end_matches('/').to_string();
        if sharepoint.url.is_empty() {
            sharepoint.url = SHAREPOINT_URL.into();
        }
        // "\\fileserver\\" and "//fileserver" are the server "fileserver".
        self.knowledge.smb.server = self.knowledge.smb.server.trim().trim_matches(['\\', '/']).to_string();
        if self.knowledge.smb.server.is_empty() {
            self.knowledge.smb.server = SMB_SERVER.into();
        }
        let capacity = std::mem::take(&mut self.models.capacity);
        self.models.capacity = capacity.into_iter().map(|(model, bytes)| (model.trim().to_uppercase(), bytes)).collect();
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        let efforts = EFFORTS.join(", ");
        if !EFFORTS.contains(&self.effort.default.as_str()) {
            return Err(ConfigError::Invalid(format!("effort.default must be one of {efforts}")));
        }
        if !["up", "down"].contains(&self.effort.rounding.as_str()) {
            return Err(ConfigError::Invalid("effort.rounding must be 'up' or 'down'".into()));
        }
        if self.effort.budget_thresholds.iter().any(|t| !EFFORTS.contains(&t.effort.as_str())) {
            return Err(ConfigError::Invalid(format!(
                "effort.budget_thresholds effort must be one of {efforts}"
            )));
        }
        // Bounded above too: Duration::from_secs_f64 panics on a number it cannot hold.
        let sane = |x: f64| x.is_finite() && x > 0.0 && x <= MAX_TIMEOUT_SECONDS;
        if !sane(self.tachyon.timeout_seconds) || !sane(self.login.timeout_seconds) {
            return Err(ConfigError::Invalid(format!(
                "tachyon.timeout_seconds and login.timeout_seconds must be positive and at most {MAX_TIMEOUT_SECONDS}"
            )));
        }
        if self.tachyon.section.chars().count() > SECTION_NAME_MAX {
            return Err(ConfigError::Invalid(format!(
                "tachyon.section must not be longer than {SECTION_NAME_MAX} characters"
            )));
        }
        if self.server.host.trim().is_empty() || self.server.port == 0 {
            return Err(ConfigError::Invalid("server.host must not be empty and server.port must not be 0".into()));
        }
        if self.models.default.trim().is_empty() {
            return Err(ConfigError::Invalid("models.default must not be empty".into()));
        }
        let sane = |(model, bytes): (&String, &usize)| !model.is_empty() && (MIN_CAPACITY..=MAX_CAPACITY).contains(bytes);
        if !self.models.capacity.iter().all(sane) {
            return Err(ConfigError::Invalid(format!(
                "models.capacity: each value must be between {MIN_CAPACITY} and {MAX_CAPACITY} bytes"
            )));
        }
        if self.tachyon.tool_namespaces.is_empty() {
            return Err(ConfigError::Invalid(
                "tachyon.tool_namespaces must not be empty (Tachyon rejects [])".into(),
            ));
        }
        let sources = [&self.knowledge.confluence, &self.knowledge.jira, &self.knowledge.bitbucket, &self.knowledge.backlog];
        let urls = sources.iter().map(|s| &s.url).chain([&self.knowledge.sharepoint.url]);
        if !urls.into_iter().all(|url| url.starts_with("https://") || url.starts_with("http://")) {
            return Err(ConfigError::Invalid("knowledge: each url must start with https:// or http://".into()));
        }
        if self.knowledge.smb.server.contains(|c: char| c.is_whitespace() || "\\/:".contains(c)) {
            return Err(ConfigError::Invalid("knowledge.smb.server must be a server's name, like fileserver".into()));
        }
        if !["auto", "ja", "zh", "en"].contains(&self.ui.language.as_str()) {
            return Err(ConfigError::Invalid("ui.language must be 'auto', 'ja', 'zh' or 'en'".into()));
        }
        Ok(())
    }
}
