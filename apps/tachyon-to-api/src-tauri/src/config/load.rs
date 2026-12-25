//! Reading and writing config.toml: settings are normalized (trimmed, upper or lower case, the
//! defaults for empty values) and then validated, from the file and from the window alike.

use std::path::Path;

use app_shared::config::{sane_timeout, MAX_TIMEOUT_SECONDS};

use super::{Config, ConfigError, SECTION, SECTION_NAME_MAX};
use crate::catalog::data::{MAX_CAPACITY, MIN_CAPACITY};
use crate::catalog::EFFORTS;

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
        self.ui.normalize();
        self.knowledge.normalize();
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
        if !sane_timeout(self.tachyon.timeout_seconds) || !sane_timeout(self.login.timeout_seconds) {
            return Err(ConfigError::Invalid(format!(
                "tachyon.timeout_seconds and login.timeout_seconds must be positive and at most {MAX_TIMEOUT_SECONDS}"
            )));
        }
        if self.tachyon.section.chars().count() > SECTION_NAME_MAX {
            return Err(ConfigError::Invalid(format!(
                "tachyon.section must not be longer than {SECTION_NAME_MAX} characters"
            )));
        }
        self.server.validate().map_err(ConfigError::Invalid)?;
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
        self.knowledge.validate().map_err(ConfigError::Invalid)?;
        self.ui.validate().map_err(ConfigError::Invalid)?;
        Ok(())
    }
}
