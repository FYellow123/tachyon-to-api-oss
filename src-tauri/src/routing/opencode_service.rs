//! The company proxy for OpenCode's background service. OpenCode takes a proxy from its
//! environment only; the service (`opencode serve --service`, which the desktop app and the
//! command line share) sends what OpenCode sends by itself: webfetch, websearch, and what runs
//! in its shell. Its settings, service.json next to opencode.jsonc, have an `env` the service
//! puts over its own environment when it starts (what `opencode service set env` writes; seen
//! with 2.4.4, 2026-12-17, however the service is started).
//!
//! Codex's `.env` (codex.rs) names the proxy by the same rules (keys).
//!
//! A service that runs already keeps what it started with: `Given` remembers what the file said
//! when, so that it is known which services have to be started anew (app/opencode.rs).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::claude::{local_keys, proxy_keys, NO_PROXY_KEYS, PROXY_KEYS};
use super::entry::Entry;
use super::files::{absent, get, loads};
use super::Target;

/// What the state file's neighbour keeps of `Given`; far more than one service lives through.
const KEPT: usize = 50;

pub(super) fn service_config_in(dir: &Path) -> PathBuf {
    dir.join("service.json")
}

/// The keys set in service.json, and in Codex's `.env`: the proxy the system finds, unless the user has one there (the
/// same `env.…` keys, with the same rules, as in Claude Code's settings.json).
pub(super) fn keys(target: &Target, own: &dyn Fn(&str) -> Value, data: &Map<String, Value>) -> Vec<(String, Value)> {
    let mut keys = proxy_keys(target, own);
    // OpenCode and Codex leave this PC out of a proxy by themselves, under its usual names only. The app may
    // listen on another ([server] host): then that has to be left out too.
    if !loopback(&target.url) {
        let proxied = target.proxy.proxy.as_ref().is_some_and(|proxy| keys.iter().any(|(_, value)| value == proxy));
        match proxied {
            true => keys.extend(local_keys(target, own, data)),
            false => keys.extend(NO_PROXY_KEYS.map(|key| (key.to_string(), own(key)))),
        }
    }
    keys
}

fn loopback(url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(url) else { return true };
    let host = url.host_str().unwrap_or_default().trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// The variables of ours in service.json.
pub(super) type Env = BTreeMap<String, String>;

pub(super) fn env_of(entry: &Entry) -> Env {
    let written = loads(&entry.written).unwrap_or_default();
    let ours = |key: &&str| {
        let value = get(&written, key);
        let before = entry.saved.get(*key).cloned().unwrap_or_else(absent);
        (entry.saved.contains_key(*key) && value != before).then(|| Some((key.to_string(), value.as_str()?.to_string()))).flatten()
    };
    PROXY_KEYS.iter().chain(&NO_PROXY_KEYS).filter_map(ours).collect()
}

/// What service.json gave a service that started at some time.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Given(Vec<Change>);

#[derive(Debug, Serialize, Deserialize)]
struct Change {
    /// ms since 1970.
    at: u64,
    env: Env,
}

impl Given {
    pub(super) fn load(file: &Path) -> Given {
        std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    /// service.json says `env` from `at` on; false: it did already.
    pub(super) fn change(&mut self, at: u64, env: Env) -> bool {
        if self.0.last().map_or(env.is_empty(), |last| last.env == env) {
            return false;
        }
        self.0.push(Change { at, env });
        let old = self.0.len().saturating_sub(KEPT);
        self.0.drain(..old);
        true
    }

    /// A service that started at `started` has something else than service.json says now.
    pub(super) fn outdated(&self, started: u64) -> bool {
        let nothing = Env::new();
        let has = self.0.iter().rev().find(|change| change.at <= started).map_or(&nothing, |change| &change.env);
        has != self.0.last().map_or(&nothing, |last| &last.env)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::routing::test_support::*;
    use crate::routing::{proxy_url, Client};

    const PROXY: &str = "http://proxy01.example:8080";

    fn behind(proxy: Option<&str>) -> Target {
        let mut target = target(&["CLAUDE_OPUS_5_5"]);
        target.proxy.proxy = proxy.map(str::to_string);
        target
    }

    fn service(s: &Scratch) -> PathBuf {
        s.dir.join("opencode").join("service.json")
    }

    fn now() -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64
    }

    #[test]
    fn the_proxy_follows_the_network_and_goes_with_the_rest() {
        let s = Scratch::new();
        let theirs = r#"{"password": "x", "env": {"FOO": "1"}}"#;
        put(&service(&s), theirs);
        assert!(s.router.follow_opencode_service(&behind(Some(PROXY))).unwrap());
        assert_eq!(read_json(&service(&s)), json!({"password": "x", "env": {"FOO": "1", "HTTPS_PROXY": PROXY, "HTTP_PROXY": PROXY}}));
        assert!(!s.router.follow_opencode_service(&behind(Some(PROXY))).unwrap());
        assert!(s.router.routed().is_empty()); // not routing
        // At home, and back.
        assert!(s.router.follow_opencode_service(&behind(None)).unwrap());
        assert_eq!(read_json(&service(&s)), json!({"password": "x", "env": {"FOO": "1"}}));
        assert!(s.router.follow_opencode_service(&behind(Some(PROXY))).unwrap());
        // Quitting, the watchdog, the next start: what undoes everything undoes this too.
        assert!(s.router.restore(None).is_empty());
        assert_eq!(read_json(&service(&s)), json!({"password": "x", "env": {"FOO": "1"}}));
        assert!(!s.state_exists());
    }

    #[test]
    fn without_a_proxy_no_file_is_made_and_ours_is_removed_again() {
        let s = Scratch::new();
        assert!(!s.router.follow_opencode_service(&behind(None)).unwrap());
        assert!(!service(&s).exists() && !s.state_exists());
        s.router.follow_opencode_service(&behind(Some(PROXY))).unwrap();
        assert!(s.router.restore_opencode_service().is_empty());
        assert!(!service(&s).exists() && !s.state_exists());
    }

    #[test]
    fn what_opencode_writes_meanwhile_stays() {
        let s = Scratch::new();
        s.router.follow_opencode_service(&behind(Some(PROXY))).unwrap();
        let mut data = read_json(&service(&s));
        data["password"] = json!("made by opencode");
        put(&service(&s), &data.to_string());
        s.router.restore_opencode_service();
        assert_eq!(read_json(&service(&s)), json!({"password": "made by opencode"}));
    }

    #[test]
    fn a_proxy_of_the_users_is_left_alone() {
        for name in ["HTTPS_PROXY", "http_proxy", "ALL_PROXY"] {
            let s = Scratch::new();
            let theirs = json!({"env": {name: "http://mine:1"}}).to_string();
            put(&service(&s), &theirs);
            assert!(!s.router.follow_opencode_service(&behind(Some(PROXY))).unwrap());
            assert_eq!(std::fs::read_to_string(service(&s)).unwrap(), theirs);
        }
        // Set with `opencode service set env` while ours was there.
        let s = Scratch::new();
        s.router.follow_opencode_service(&behind(Some(PROXY))).unwrap();
        put(&service(&s), &json!({"env": {"HTTPS_PROXY": "http://mine:1", "HTTP_PROXY": PROXY}}).to_string());
        assert!(s.router.follow_opencode_service(&behind(Some(PROXY))).unwrap());
        assert_eq!(read_json(&service(&s)), json!({"env": {"HTTPS_PROXY": "http://mine:1"}}));
        s.router.restore(None);
        assert_eq!(read_json(&service(&s)), json!({"env": {"HTTPS_PROXY": "http://mine:1"}}));
    }

    #[test]
    fn the_app_itself_is_left_out_of_the_proxy_wherever_it_listens() {
        let s = Scratch::new();
        let mut elsewhere = behind(Some(PROXY));
        elsewhere.url = proxy_url("192.168.1.5", 8787);
        s.router.follow_opencode_service(&elsewhere).unwrap();
        assert_eq!(read_json(&service(&s))["env"]["NO_PROXY"], "localhost,127.0.0.1,192.168.1.5");
        elsewhere.proxy.proxy = None;
        s.router.follow_opencode_service(&elsewhere).unwrap();
        assert_eq!(read_json(&service(&s)), json!({}));
    }

    #[test]
    fn switching_the_routing_off_leaves_the_service_to_its_own_switch() {
        let s = Scratch::new();
        s.router.apply(Client::Opencode, &behind(Some(PROXY))).unwrap();
        s.router.follow_opencode_service(&behind(Some(PROXY))).unwrap();
        s.router.restore(Some(Client::Opencode));
        assert_eq!(read_json(&service(&s))["env"]["HTTPS_PROXY"], PROXY); // the MCP server may still be there
        s.router.restore_opencode_service();
        assert!(!service(&s).exists());
    }

    #[test]
    fn a_service_is_outdated_while_the_file_is_followed_and_says_something_else() {
        let s = Scratch::new();
        let before = now() - 60_000;
        assert!(!s.router.opencode_service_outdated(before)); // nothing is followed yet
        s.router.follow_opencode_service(&behind(Some(PROXY))).unwrap();
        assert!(s.router.opencode_service_outdated(before));
        std::thread::sleep(std::time::Duration::from_millis(5));
        let restarted = now();
        assert!(!s.router.opencode_service_outdated(restarted));
        std::thread::sleep(std::time::Duration::from_millis(5));
        // The app quits: the service is left alone, and needs nothing when the app is back.
        s.router.restore(None);
        assert!(!s.router.opencode_service_outdated(restarted));
        std::thread::sleep(std::time::Duration::from_millis(5));
        let without_the_app = now();
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.router.follow_opencode_service(&behind(Some(PROXY))).unwrap();
        assert!(!s.router.opencode_service_outdated(restarted));
        assert!(s.router.opencode_service_outdated(without_the_app));
        // Another network: no proxy any more.
        s.router.follow_opencode_service(&behind(None)).unwrap();
        assert!(s.router.opencode_service_outdated(restarted));
        assert!(!s.router.opencode_service_outdated(without_the_app));
    }

    #[test]
    fn the_app_started_at_home_after_quitting_in_the_office() {
        let s = Scratch::new();
        s.router.follow_opencode_service(&behind(Some(PROXY))).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let in_the_office = now();
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.router.restore(None);
        assert!(!s.router.follow_opencode_service(&behind(None)).unwrap()); // the file is fine
        assert!(s.router.opencode_service_outdated(in_the_office)); // the service is not
    }

    #[test]
    fn only_so_many_changes_are_kept() {
        let mut given = Given::default();
        assert!(!given.change(1, Env::new()));
        for at in 0..200 {
            assert!(given.change(at, Env::from([("env.HTTPS_PROXY".to_string(), at.to_string())])));
        }
        assert_eq!(given.0.len(), KEPT);
        assert!(!given.outdated(199) && given.outdated(198));
    }
}
