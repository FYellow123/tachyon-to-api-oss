//! The settings both apps have, in the one file they share: Tachyon to API's config.toml (every
//! key optional). Knowledge MCP knows only these (`Common`) and leaves the rest of the file as
//! it is; there is one place for the tokens, and nothing to carry over from one app to the other.
//! Only one of the apps runs at a time (running.rs).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::knowledge::Knowledge;

/// The folder of the shared files: Tachyon to API's identifier, under the system's folders for
/// the apps' settings and data.
pub const FOLDER: &str = "io.github.fyellow123.tachyon-to-api";
pub const FILE: &str = "config.toml";

/// Where both apps keep their logs, each in a file of its own.
pub fn log_folder() -> Option<PathBuf> {
    match cfg!(target_os = "macos") {
        true => Some(std::env::home_dir()?.join("Library/Logs").join(FOLDER)),
        false => Some(crate::clients::env_dir("LOCALAPPDATA")?.join(FOLDER).join("logs")),
    }
}
/// The longest a timeout can be set to (a day).
pub const MAX_TIMEOUT_SECONDS: f64 = 86_400.0;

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
    /// Keep each request's full prompt and the model's raw output, and the MCP tools' answers (they
    /// contain user code).
    pub enabled: bool,
}

impl Server {
    pub fn validate(&self) -> Result<(), String> {
        match self.host.trim().is_empty() || self.port == 0 {
            true => Err("server.host must not be empty and server.port must not be 0".into()),
            false => Ok(()),
        }
    }
}

impl Ui {
    pub fn normalize(&mut self) {
        self.language = self.language.to_lowercase();
    }

    pub fn validate(&self) -> Result<(), String> {
        match ["auto", "ja", "zh", "en"].contains(&self.language.as_str()) {
            true => Ok(()),
            false => Err("ui.language must be 'auto', 'ja', 'zh' or 'en'".into()),
        }
    }
}

/// A timeout that can be waited for: Duration::from_secs_f64 panics on a number it cannot hold.
pub fn sane_timeout(seconds: f64) -> bool {
    seconds.is_finite() && seconds > 0.0 && seconds <= MAX_TIMEOUT_SECONDS
}

/// The sections both apps read and write.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Common {
    pub server: Server,
    pub login: Login,
    pub ui: Ui,
    pub debug: Debug,
    pub knowledge: Knowledge,
}

/// Keep a settings file that cannot be used beside it: the next setting that changes writes the
/// defaults over it, and it holds the tokens and the API key. Where it is kept; None: it could not be.
pub fn keep_unusable(path: &Path) -> Option<PathBuf> {
    let kept = path.with_extension("toml.invalid");
    std::fs::copy(path, &kept).ok().map(|_| kept)
}

impl Common {
    /// Load the file if it exists (a missing file means all defaults). Err: why it cannot be used.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("cannot read {}: {e}", path.display())),
        }
    }

    fn parse(text: &str) -> Result<Self, String> {
        let common: Common = toml::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
        common.checked()
    }

    /// Normalized and validated, from the file and from the window alike.
    pub fn checked(mut self) -> Result<Self, String> {
        self.ui.normalize();
        self.knowledge.normalize();
        self.server.validate()?;
        self.ui.validate()?;
        self.knowledge.validate()?;
        if !sane_timeout(self.login.timeout_seconds) {
            return Err(format!("login.timeout_seconds must be positive and at most {MAX_TIMEOUT_SECONDS}"));
        }
        Ok(self)
    }

    /// Write these sections into the file; its others stay, and so does what a newer version of the
    /// other app has added to these. A file that is no TOML is not written over: it may hold tokens.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let broken = |e: toml::de::Error| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string());
        let mut file: toml::Table = match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(text.trim_start_matches('\u{feff}')).map_err(broken)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => toml::Table::new(),
            Err(e) => return Err(e),
        };
        let table = |common: &Self| toml::Table::try_from(common).expect("settings serialize");
        let known = file.clone().try_into::<Self>().map(|old| table(&old)).unwrap_or_default();
        merge(&mut file, &known, table(self));
        let text = toml::to_string_pretty(&file).expect("settings serialize");
        crate::atomic::write(path, text.as_bytes())
    }
}

/// Put `new` in place of what `file` has of it. `known`: the file as this version reads it; a key
/// that is not in `new` any more goes when it is there, and stays when this version does not know it.
fn merge(file: &mut toml::Table, known: &toml::Table, new: toml::Table) {
    file.retain(|key, _| new.contains_key(key) || !known.contains_key(key));
    for (key, value) in new {
        match (file.get_mut(&key), known.get(&key), value) {
            (Some(toml::Value::Table(file)), Some(toml::Value::Table(known)), toml::Value::Table(new)) => merge(file, known, new),
            (_, _, value) => {
                file.insert(key, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_keeps_the_settings_of_a_newer_version() {
        let dir = crate::testing::temp_dir("newer-config");
        let path = dir.join(FILE);
        std::fs::write(&path, "[server]\nport = 8790\nnewer = 1\n[knowledge]\nnewer = true\n[knowledge.jira]\ntoken = \"old\"\nnewer = \"x\"\n").unwrap();
        let mut common = Common::load(&path).unwrap();
        common.knowledge.jira.token.clear();
        common.save(&path).unwrap();
        assert_eq!(Common::load(&path).unwrap(), common);
        let file: toml::Table = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!((&file["server"]["newer"], &file["knowledge"]["newer"]), (&1.into(), &true.into()));
        assert_eq!(file["knowledge"]["jira"]["newer"].as_str(), Some("x"));

        let table = |text: &str| toml::from_str::<toml::Table>(text).unwrap();
        let mut file = table("gone = 1\nunknown = 2\nkept = 3");
        merge(&mut file, &table("gone = 1\nkept = 3"), table("kept = 4"));
        assert_eq!(file, table("unknown = 2\nkept = 4"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn saving_leaves_the_other_apps_sections_as_they_are() {
        let dir = crate::testing::temp_dir("common-config");
        let path = dir.join(FILE);
        assert_eq!(Common::load(&path).unwrap(), Common::default()); // no file
        std::fs::write(&path, "[server]\nport = 8790\n[tachyon]\nworkspace = \"w\"\n[[models.aliases]]\npattern = \"a\"\ntarget = \"b\"\n[knowledge.jira]\ntoken = \"old\"\n").unwrap();
        let mut common = Common::load(&path).unwrap();
        assert_eq!((common.server.port, common.knowledge.jira.token.as_str()), (8790, "old"));
        common.knowledge.jira.token = "new".into();
        common.knowledge.mcp = true;
        common.save(&path).unwrap();
        assert_eq!(Common::load(&path).unwrap(), common);
        let file: toml::Table = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(file["tachyon"]["workspace"].as_str(), Some("w"));
        assert_eq!(file["models"]["aliases"][0]["target"].as_str(), Some("b"));

        std::fs::write(&path, "token = ").unwrap(); // broken: kept for the user to look at
        assert!(Common::load(&path).is_err() && common.save(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "token = ");

        // TOML, with a value nobody can use: saved over, so it is kept beside.
        let text = "[ui]\nlanguage = \"fr\"\n[knowledge.jira]\ntoken = \"secret\"\n";
        std::fs::write(&path, text).unwrap();
        assert!(Common::load(&path).is_err());
        assert_eq!(std::fs::read_to_string(keep_unusable(&path).unwrap()).unwrap(), text);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn values_nobody_can_use_are_refused() {
        for text in ["[server]\nport = 0", "[login]\ntimeout_seconds = -1.0", "[ui]\nlanguage = \"fr\"", "[knowledge.jira]\nurl = \"jira\""] {
            assert!(Common::parse(text).is_err(), "{text}");
        }
        assert_eq!(Common::parse("[ui]\nlanguage = \"JA\"").unwrap().ui.language, "ja");
    }
}
