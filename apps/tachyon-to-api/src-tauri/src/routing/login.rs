//! What Claude Code has of its own outside settings.json: a login or a key (a claude.ai login, a
//! Console login, a key or token in its environment), or another gateway. With a login and no
//! gateway, routing leaves Claude Code's own models with it and only adds Tachyon's to /model
//! (claude::keeps_its_models).
//!
//! Only whether there is one is looked at: a credential is never kept, logged or passed on.

use std::path::Path;

use serde_json::Value;

use super::{claude_config_dir, claude_json};
use super::files::{loads, read};

/// The variables Claude Code takes a credential from.
pub(super) const CREDENTIALS: [&str; 3] = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN"];
/// The variable that names the gateway Claude Code's requests go to.
pub(super) const GATEWAY: &str = "ANTHROPIC_BASE_URL";

/// See the module.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClaudeOwn {
    /// It can send requests without the app: it is logged in, or its environment has a key.
    pub login: bool,
    /// No login was found, but a file that may hold one could not be read: a client that is
    /// routed stays routed as it is.
    pub unsure: bool,
    /// Its environment names a gateway: its own models go there, which the proxy cannot follow.
    pub gateway: bool,
}

/// What the user's Claude Code has. Reads two small files and the environment (on a Mac it asks
/// the keychain whether the login is there, not for the login): not for an async thread.
pub fn claude_own() -> ClaudeOwn {
    let named = |name: &str| !crate::net::environment(name).is_empty();
    let stored = match (claude_config_dir(), claude_json()) {
        (Some(dir), Some(json)) => stored_login(&dir, &json),
        _ => Ok(false),
    };
    let login = matches!(stored, Ok(true)) || CREDENTIALS.into_iter().any(named) || in_keychain();
    ClaudeOwn { login, unsure: !login && stored.is_err(), gateway: named(GATEWAY) }
}

/// A file is there, but what it says cannot be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Unreadable;

/// What a file of a client's says (None: there is no such file). The client may be writing it at
/// this moment: it is read again before it counts as unreadable.
pub(super) fn stored<T>(path: &Path, parse: impl Fn(&str) -> Option<T>) -> Result<Option<T>, Unreadable> {
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        match read(path) {
            Ok(None) => return Ok(None),
            Ok(Some(text)) => {
                if let Some(said) = parse(&text) {
                    return Ok(Some(said));
                }
            }
            Err(_) => {}
        }
    }
    log::warn!("cannot read {}: whether there is a login is not known", path.display());
    Err(Unreadable)
}

/// Claude Code's files hold a login: `.credentials.json` in its config folder (a claude.ai
/// login, where it is not in the system's keychain) or the key of a Console login in
/// `.claude.json`.
fn stored_login(config_dir: &Path, claude_json: &Path) -> Result<bool, Unreadable> {
    let file = |path: &Path| stored(path, |text| loads(text).ok());
    let filled = |value: &Value| value.as_str().is_some_and(|text| !text.trim().is_empty());
    let subscription = file(&config_dir.join(".credentials.json")).map(|file| {
        let login = file.and_then(|file| file.get("claudeAiOauth").cloned()).unwrap_or_default();
        filled(&login["accessToken"]) || filled(&login["refreshToken"])
    });
    if subscription == Ok(true) {
        return subscription;
    }
    let console = file(claude_json).map(|file| file.is_some_and(|file| file.get("primaryApiKey").is_some_and(filled)));
    if console == Ok(true) { console } else { subscription.and(console) }
}

/// macOS: Claude Code keeps its login in the keychain. Asked without the secret (no prompt);
/// with CLAUDE_CONFIG_DIR set the entry has another name, which is not looked for.
#[cfg(target_os = "macos")]
fn in_keychain() -> bool {
    if app_shared::clients::env_dir("CLAUDE_CONFIG_DIR").is_some() {
        return false;
    }
    ["Claude Code-credentials", "Claude Code"].into_iter().any(|service| {
        let found = std::process::Command::new("/usr/bin/security")
            .args(["find-generic-password", "-s", service])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        found.is_ok_and(|status| status.success())
    })
}

#[cfg(not(target_os = "macos"))]
fn in_keychain() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::test_support::{put, Scratch};

    #[test]
    fn a_login_is_what_claude_codes_files_hold() {
        let s = Scratch::new();
        let (dir, json) = (s.dir.join("claude"), s.dir.join(".claude.json"));
        assert_eq!(stored_login(&dir, &json), Ok(false), "no files");

        put(&dir.join(".credentials.json"), r#"{"claudeAiOauth": {"accessToken": "", "refreshToken": " "}}"#);
        put(&json, r#"{"oauthAccount": {"emailAddress": "someone@example.com"}, "primaryApiKey": ""}"#);
        assert_eq!(stored_login(&dir, &json), Ok(false), "logged out: the entries are empty");

        put(&dir.join(".credentials.json"), r#"{"claudeAiOauth": {"accessToken": "a", "refreshToken": "r"}}"#);
        assert_eq!(stored_login(&dir, &json), Ok(true), "a claude.ai login");

        for half in ["", r#"{"claudeAiOauth": {"acc"#] {
            put(&dir.join(".credentials.json"), half);
            assert_eq!(stored_login(&dir, &json), Err(Unreadable), "being written");
        }
        put(&json, r#"{"primaryApiKey": "k"}"#);
        assert_eq!(stored_login(&dir, &json), Ok(true), "a Console login");
    }
}
