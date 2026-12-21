//! Claude Code's settings.json: its /model list (modelPicker), and the default model and
//! effort, which follow the app's defaults while they still hold what we wrote.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::files::{absent, get, set};
use super::entry::{Entry, Followed};
use super::{env_dir, Target};
use crate::catalog::{context_window, display_name, resolve_default};
use crate::i18n;
use crate::json::truthy;

/// Claude Code /model rows are 'tachyon/<id>'; the proxy strips the prefix and passes the id
/// through, so a row always gets exactly that model (the claude-* family aliases do not apply).
pub(super) const PICKER_PREFIX: &str = "tachyon/";
/// Claude Code recognizes 'tachyon/claude-opus-5-5' as Opus 5.5 by itself (a 1M window). Other
/// models borrow Opus 4.6's client-side handling: /effort and thinking work.
const PICKER_BEHAVES_AS: &str = "claude-opus-4-6";
/// Opus 4.6 has a 200K window, or 1M with this tag on the row id. Claude Code drops the tag
/// before sending (and adds the context-1m beta header, which the proxy ignores).
const LONG_CONTEXT: &str = "[1m]";
/// The range Claude Code accepts for autoCompactWindow.
const COMPACT_WINDOW_RANGE: (u64, u64) = (100_000, 1_000_000);

/// Claude Code's persisted effort level (settings.json).
pub(super) const EFFORT_KEY: &str = "effortLevel";

/// Claude Code's config folder: $CLAUDE_CONFIG_DIR, or ~/.claude. Where the clients' files are
/// is said here and in opencode.rs only (clients/places.rs asks them).
pub(crate) fn claude_config_dir() -> Option<PathBuf> {
    env_dir("CLAUDE_CONFIG_DIR").or_else(|| Some(std::env::home_dir()?.join(".claude")))
}

/// Claude Code's .claude.json (its MCP servers, what it remembers of projects): in
/// $CLAUDE_CONFIG_DIR when that is set, else in the home folder.
pub(crate) fn claude_json() -> Option<PathBuf> {
    let dir = env_dir("CLAUDE_CONFIG_DIR").or_else(std::env::home_dir)?;
    Some(dir.join(".claude.json"))
}

pub(super) fn claude_settings_in(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

/// Claude Code reads one or the other first, depending on which of its parts sends the request
/// (they are one variable on Windows, two elsewhere): both are set.
pub(super) const NO_PROXY_KEYS: [&str; 2] = ["env.NO_PROXY", "env.no_proxy"];
/// This PC, in NO_PROXY.
const LOCAL_HOSTS: [&str; 2] = ["localhost", "127.0.0.1"];
/// A proxy for Claude Code's own requests, see proxy_keys.
pub(super) const PROXY_KEYS: [&str; 2] = ["env.HTTPS_PROXY", "env.HTTP_PROXY"];
/// The user's own proxy in settings.json: under any of these, ours is not written.
const THEIR_PROXY: [&str; 6] = ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"];

/// The keys routing sets in settings.json, besides the default model and effort (see
/// claude_model and claude_effort). `local`: only what keeps this PC out of a proxy, see
/// Router::apply_local. `own` is the user's value of a key (before we set it), `data` the file
/// as it is now.
pub(super) fn keys(target: &Target, local: bool, own: &dyn Fn(&str) -> Value, data: &Map<String, Value>) -> Vec<(String, Value)> {
    let mut keys = local_keys(target, own, data);
    if local {
        return keys;
    }
    keys.extend([
        ("env.ANTHROPIC_BASE_URL".into(), json!(target.url)),
        ("env.ANTHROPIC_AUTH_TOKEN".into(), json!(target.key)),
        ("env.ANTHROPIC_API_KEY".into(), absent()), // would compete with the auth token
        ("modelPicker".into(), claude_model_picker(&target.models, &target.info, target.language)),
    ]);
    keys.extend(proxy_keys(target, own));
    // Compact before Tachyon's capacity: Claude Code takes min(model window, this). Keyed by
    // the row id without its tag; for Claude rows Claude Code also applies it to the same model
    // under its own names (the Default row's opus, the background haiku).
    for m in &target.models {
        let (low, high) = COMPACT_WINDOW_RANGE;
        let window = context_window(m).clamp(low, high);
        keys.push((format!("modelSettings.{}.autoCompactWindow", picker_key(m)), json!(window)));
    }
    keys
}

/// NO_PROXY with this PC in it. Claude Code leaves no address out of a proxy by itself: in a
/// terminal with HTTPS_PROXY and no NO_PROXY for this PC, its requests to the app and to the
/// app's MCP server go to that proxy (they hang, or come back as 407). settings.json's value
/// replaces the terminal's, so the entries the environment has are kept, with the user's own in
/// settings.json and what is in the file now (added while routed).
pub(super) fn local_keys(target: &Target, own: &dyn Fn(&str) -> Value, data: &Map<String, Value>) -> Vec<(String, Value)> {
    fn split(text: &str) -> impl Iterator<Item = &str> {
        text.split(|c: char| c == ',' || c.is_whitespace()).filter(|entry| !entry.is_empty())
    }
    let mut entries: Vec<String> = Vec::new();
    let mut add = |text: &str| {
        for entry in split(text) {
            if !entries.iter().any(|known| known.eq_ignore_ascii_case(entry)) {
                entries.push(entry.to_string());
            }
        }
    };
    for key in NO_PROXY_KEYS {
        for value in [own(key), get(data, key)] {
            add(value.as_str().unwrap_or_default());
        }
    }
    target.proxy.no_proxy.iter().for_each(|value| add(value));
    LOCAL_HOSTS.iter().for_each(|host| add(host));
    // The app's address, when [server] host is not one of those.
    if let Some(host) = reqwest::Url::parse(&target.url).ok().and_then(|url| url.host_str().map(str::to_string)) {
        add(host.trim_start_matches('[').trim_end_matches(']'));
    }
    // A value that has them all stays as it is written.
    let complete = |now: &Value| now.as_str().is_some_and(|text| entries.iter().all(|entry| split(text).any(|has| has.eq_ignore_ascii_case(entry))));
    let value = |key: &&str| Some(get(data, key)).filter(complete).unwrap_or_else(|| json!(entries.join(",")));
    NO_PROXY_KEYS.iter().map(|key| (key.to_string(), value(key))).collect()
}

/// The proxy for what Claude Code sends by itself (WebFetch, its updates, git in its shell):
/// the one the system finds, which Claude Code does not look for. Not written over a proxy the
/// user has in settings.json; taken back when the system finds none any more (another network).
pub(super) fn proxy_keys(target: &Target, own: &dyn Fn(&str) -> Value) -> Vec<(String, Value)> {
    let theirs = |key: &str| own(key).as_str().is_some_and(|proxy| !proxy.is_empty());
    let ours = target.proxy.proxy.as_ref().filter(|_| !THEIR_PROXY.iter().any(|name| theirs(&format!("env.{name}"))));
    let key = |key: &&str| (key.to_string(), ours.map_or_else(|| own(key), |proxy| json!(proxy)));
    PROXY_KEYS.iter().filter(|key| !theirs(key)).map(key).collect()
}

/// Claude Code's effortLevel for the app's default effort. Claude Code keeps at most "xhigh"
/// (max is for one session only), so MAX is written as xhigh.
pub(super) fn claude_effort(effort: &str) -> &'static str {
    match effort {
        "LIGHT" => "low",
        "MEDIUM" => "medium",
        "VERY_HIGH" | "MAX" => "xhigh",
        _ => "high",
    }
}

/// See Router::refresh.
pub(super) fn follow_default_effort(data: &mut Map<String, Value>, entry: &mut Entry, target: &Target, force: bool) {
    let ours = claude_effort(&target.default_effort);
    match &mut entry.effort {
        Some(effort) => {
            if !force && get(data, EFFORT_KEY) != json!(effort.ours) {
                return;
            }
            effort.ours = ours.into();
        }
        None => entry.effort = Some(Followed { ours: ours.into(), before: get(data, EFFORT_KEY) }),
    }
    set(data, EFFORT_KEY, &json!(ours));
}

/// What Claude Code's own default model (an Opus) maps to.
const CLAUDE_CODES_OWN_DEFAULT: &str = "latest:CLAUDE_OPUS";

/// The Claude Code default model for the app's default model: its /model row, or None when that
/// is what Claude Code uses anyway.
pub(super) fn claude_model(target: &Target) -> Option<String> {
    if target.default_model == CLAUDE_CODES_OWN_DEFAULT {
        return None;
    }
    Some(picker_model_id(&resolve_default(&target.default_model, &target.models)))
}

/// See Router::refresh.
pub(super) fn follow_default_model(data: &mut Map<String, Value>, entry: &mut Entry, target: &Target, force: bool) {
    let ours = entry.model.as_ref().is_some_and(|model| get(data, "model") == json!(model));
    if !force && !ours {
        return;
    }
    entry.model = claude_model(target);
    let value = match &entry.model {
        Some(model) => json!(model),
        None => entry.picked.get("model").cloned().unwrap_or_else(absent), // Claude Code's own
    };
    set(data, "model", &value);
}

/// "CLAUDE_OPUS_5_5" -> "tachyon/claude-opus-5-5" (also the row's modelSettings key).
fn picker_key(model: &str) -> String {
    format!("{PICKER_PREFIX}{}", model.to_lowercase().replace('_', "-"))
}

/// The /model row id: "tachyon/claude-opus-5-5", "tachyon/gpt-6-luna[1m]".
fn picker_model_id(model: &str) -> String {
    let key = picker_key(model);
    if borrows_handling(model) { key + LONG_CONTEXT } else { key }
}

/// Models Claude Code does not know, which borrow PICKER_BEHAVES_AS.
fn borrows_handling(model: &str) -> bool {
    !model.starts_with("CLAUDE_")
}

/// Claude Code `modelPicker`: /model lists exactly the Tachyon chat models.
fn claude_model_picker(models: &[String], info: &HashMap<String, Value>, language: &str) -> Value {
    let options: Vec<Value> = models
        .iter()
        .map(|m| {
            let mut row = json!({
                "model": picker_model_id(m),
                "label": display_name(m),
                "description": describe(info.get(m), language),
            });
            if borrows_handling(m) {
                row["behavesAs"] = json!(PICKER_BEHAVES_AS);
            }
            row
        })
        .collect();
    json!({"replaceBuiltInOptions": true, "options": options})
}

fn describe(record: Option<&Value>, language: &str) -> String {
    let empty = json!({});
    let record = record.unwrap_or(&empty);
    let mut parts = vec!["Tachyon".to_string()];
    let price = &record["pricePerThousandTokens"];
    if truthy(&record["isFree"]) {
        parts.push(i18n::t("model.free", Some(language), &[]));
    } else if let Some(price) = price.as_f64() {
        parts.push(i18n::t("model.price", Some(language), &[("price", &price_text(price))]));
    }
    if truthy(&record["isAcceptingImageInput"]) {
        parts.push(i18n::t("model.images", Some(language), &[]));
    }
    if truthy(&record["isEndOfSupport"]) {
        parts.push(i18n::t("model.end_of_support", Some(language), &[]));
    }
    parts.join(" · ")
}

/// A price in yen (Tachyon's credits) as a whole number, like the window's usage page: "4";
/// one that rounds to 0 but is not free is "<1".
fn price_text(price: f64) -> String {
    // round(): halves up like the window's Intl.NumberFormat ("{:.0}" would make 0.5 "0").
    if price > 0.0 && price < 0.5 { "<1".to_string() } else { price.round().to_string() }
}

#[cfg(test)]
mod tests;
