//! Claude Code's settings.json: its /model list (modelPicker), and the default model and
//! effort, which follow the app's defaults while they still hold what we wrote.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::files::{absent, get};
use super::login::{CREDENTIALS, GATEWAY};
use super::{env_dir, Target, MODEL_PREFIX, ROUTE_HEADER};
use crate::catalog::{context_window, display_name, resolve_default};
use crate::i18n;
use crate::json::truthy;

/// Claude Code /model rows are 'tachyon/<id>'; the proxy strips the prefix and passes the id
/// through, so a row always gets exactly that model (the claude-* family aliases do not apply).
pub(super) const PICKER_PREFIX: &str = MODEL_PREFIX;
/// What a Claude model's Tachyon id starts with, and its name in Claude Code.
const CLAUDE_FAMILY: &str = "CLAUDE_";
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

/// Claude Code has a login or key of its own (and no gateway of its own): it keeps it, with its
/// own models, and routing only adds Tachyon's models to /model. The proxy passes the requests
/// for the models that are not Tachyon's on to Anthropic as they are (server/onward.rs). Without
/// one, every request is Tachyon's, as the app's key in ANTHROPIC_AUTH_TOKEN makes it.
///
/// `own` is the user's value of a key. With another gateway of the user's the requests for
/// Claude Code's own models would have to go there, which the proxy does not do: routed whole.
pub(super) fn keeps_its_models(target: &Target, own: &dyn Fn(&str) -> Value) -> bool {
    // The app's own key, left there by a routing that could not be undone, is no login.
    let has = |key: &str| own(key).as_str().is_some_and(|value| !value.trim().is_empty() && value != target.key);
    let gateway = target.claude.gateway || has(&format!("env.{GATEWAY}"));
    let login = target.claude.login || has("apiKeyHelper") || CREDENTIALS.iter().any(|name| has(&format!("env.{name}")));
    login && !gateway
}

/// The keys routing sets in settings.json, besides the default model and effort (see
/// claude_model and claude_effort). `local`: only what keeps this PC out of a proxy, see
/// Router::apply_local. `own` is the user's value of a key (before we set it), `data` the file
/// as it is now.
pub(super) fn keys(target: &Target, local: bool, own: &dyn Fn(&str) -> Value, data: &Map<String, Value>) -> Vec<(String, Value)> {
    let mut keys = local_keys(target, own, data);
    if local {
        return keys;
    }
    let mixed = keeps_its_models(target, own);
    keys.push(("env.ANTHROPIC_BASE_URL".into(), json!(target.url)));
    if mixed {
        // Claude Code's own credential stays in Authorization / x-api-key: the app's key goes
        // in a header of its own.
        keys.push((CUSTOM_HEADERS.into(), json!(with_route_header(&own(CUSTOM_HEADERS), &target.key))));
    } else {
        keys.extend([
            ("env.ANTHROPIC_AUTH_TOKEN".into(), json!(target.key)),
            ("env.ANTHROPIC_API_KEY".into(), absent()), // would compete with the auth token
        ]);
    }
    let theirs = Some(own("modelPicker")).filter(Value::is_object).filter(|picker| *picker != absent()).unwrap_or_else(|| json!({}));
    keys.push(("modelPicker".into(), claude_model_picker(target, mixed.then_some(&theirs))));
    keys.extend(proxy_keys(target, own));
    // Compact before Tachyon's capacity: Claude Code takes min(model window, this). Keyed by
    // the row id without its tag. A Claude row named as Claude Code names the model
    // ("tachyon/claude-opus-5-5") passes it on to that model under its own names (the Default
    // row's opus, the background haiku), which are Tachyon's too then; a row that keeps its
    // name out of the id (picker_key) keeps the window to itself.
    for m in &target.models {
        let (low, high) = COMPACT_WINDOW_RANGE;
        let window = context_window(m).clamp(low, high);
        keys.push((format!("modelSettings.{}.autoCompactWindow", picker_key(m, mixed)), json!(window)));
    }
    keys
}

/// Claude Code's extra request headers: "Name: Value" lines.
const CUSTOM_HEADERS: &str = "env.ANTHROPIC_CUSTOM_HEADERS";

/// The lines that are not the proxy's.
fn their_headers(text: &str) -> Vec<&str> {
    let ours = |line: &&str| line.split(':').next().is_some_and(|name| name.trim().eq_ignore_ascii_case(ROUTE_HEADER));
    text.lines().filter(|line| !line.trim().is_empty() && !ours(line)).collect()
}

/// A row of /model that names a model of ours.
fn our_row(row: &Value) -> bool {
    row["model"].as_str().is_some_and(|id| id.to_lowercase().starts_with(PICKER_PREFIX))
}

/// The keys that hold the user's part and ours while Claude Code keeps its own models.
pub(super) const SHARED_KEYS: [&str; 2] = [CUSTOM_HEADERS, "modelPicker"];

/// The user's part of one of SHARED_KEYS, whose value is `now` (absent(): nothing of theirs).
pub(super) fn their_part(key: &str, now: &Value) -> Value {
    if *now == absent() {
        return absent();
    }
    if key == CUSTOM_HEADERS {
        let Some(text) = now.as_str() else { return now.clone() };
        let lines = their_headers(text);
        return if lines.is_empty() { absent() } else { json!(lines.join("\n")) };
    }
    let Some(mut picker) = now.as_object().cloned() else { return now.clone() };
    if let Some(rows) = picker.get_mut("options").and_then(Value::as_array_mut) {
        rows.retain(|row| !our_row(row));
        if rows.is_empty() {
            picker.shift_remove("options");
        }
    }
    if picker.is_empty() { absent() } else { Value::Object(picker) }
}

/// The user's ANTHROPIC_CUSTOM_HEADERS with the proxy's header (ROUTE_HEADER) as the last line.
fn with_route_header(theirs: &Value, key: &str) -> String {
    let mut lines = their_headers(theirs.as_str().unwrap_or_default());
    let line = format!("{ROUTE_HEADER}: {key}");
    lines.push(&line);
    lines.join("\n")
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

/// What Claude Code's own default model (an Opus) maps to.
const CLAUDE_CODES_OWN_DEFAULT: &str = "latest:CLAUDE_OPUS";

/// The Claude Code default model for the app's default model: its /model row, or None when that
/// is what Claude Code uses anyway.
pub(super) fn claude_model(target: &Target) -> Option<String> {
    if target.default_model == CLAUDE_CODES_OWN_DEFAULT {
        return None;
    }
    Some(picker_model_id(&resolve_default(&target.default_model, &target.models), false))
}

/// A model's name as Claude Code writes it: "CLAUDE_OPUS_5_5" -> "claude-opus-5-5".
pub(super) fn claude_name(model: &str) -> String {
    model.to_lowercase().replace('_', "-")
}

/// "CLAUDE_OPUS_5_5" -> "tachyon/claude-opus-5-5" (also the row's modelSettings key). `mixed`
/// (keeps_its_models): "tachyon/opus-5-5", which Claude Code does not take for its own Opus 5.5,
/// so the row's settings stay the row's (catalog::resolve_model knows both).
fn picker_key(model: &str, mixed: bool) -> String {
    let name = if mixed { model.strip_prefix(CLAUDE_FAMILY).unwrap_or(model) } else { model };
    format!("{PICKER_PREFIX}{}", claude_name(name))
}

/// The /model row id: "tachyon/claude-opus-5-5", "tachyon/gpt-6-luna[1m]".
fn picker_model_id(model: &str, mixed: bool) -> String {
    let key = picker_key(model, mixed);
    if borrows_handling(model) { key + LONG_CONTEXT } else { key }
}

/// Models Claude Code does not know, which borrow PICKER_BEHAVES_AS.
fn borrows_handling(model: &str) -> bool {
    !model.starts_with(CLAUDE_FAMILY)
}

/// Claude Code `modelPicker`: /model lists exactly the Tachyon chat models; or, where Claude Code
/// keeps its own models (`theirs`: the user's own modelPicker), its own list with them added.
fn claude_model_picker(target: &Target, theirs: Option<&Value>) -> Value {
    let mixed = theirs.is_some();
    let rows = target.models.iter().map(|m| {
        let mut row = json!({
            "model": picker_model_id(m, mixed),
            "label": display_name(m),
            "description": describe(target.info.get(m), target.language),
        });
        if borrows_handling(m) {
            row["behavesAs"] = json!(PICKER_BEHAVES_AS);
        } else if mixed {
            // The id no longer says which Claude it is.
            row["behavesAs"] = json!(claude_name(m));
        }
        row
    });
    let Some(theirs) = theirs else {
        return json!({"replaceBuiltInOptions": true, "options": rows.collect::<Vec<_>>()});
    };
    // Their rows first; one that names a model of ours (left by an earlier routing) is ours.
    let kept = theirs["options"].as_array().into_iter().flatten().filter(|row| !our_row(row)).cloned();
    let mut picker = theirs.as_object().cloned().unwrap_or_default();
    picker.insert("options".into(), kept.chain(rows).collect());
    Value::Object(picker)
}

pub(super) fn describe(record: Option<&Value>, language: &str) -> String {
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
