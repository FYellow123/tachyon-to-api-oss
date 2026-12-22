//! Codex's config.toml (its command line, the desktop app and the editor extension share it), in
//! one of two ways:
//! - It has no login of its own: a provider of ours with Tachyon's models only, and the default
//!   model and effort, which follow the app's. Such a provider asks for no login.
//! - It is logged in (ChatGPT, or an API key): it keeps its login, models and defaults, and
//!   Tachyon's models are added to its list. A conversation of Codex's belongs to one provider,
//!   so both kinds of models have to come from OpenAI's: that one gets the proxy's address,
//!   where OpenAI's requests go on to OpenAI (server/responses.rs).
//!
//! Where Codex takes its model list from (0.179): with a ChatGPT login from the provider's
//! address, so the proxy adds Tachyon's to the answer. Otherwise from the file
//! `model_catalog_json` names, which the app writes (catalog); it replaces Codex's own list, so
//! with an API key the file has Codex's own models too. A file Codex cannot read keeps it from
//! starting at all: it is tried before Codex is pointed at it (clients/codex.rs).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::claude::{claude_name, describe};
use super::formats::Format;
use super::login::stored;
use super::{env_dir, Target, MODEL_PREFIX};
use crate::catalog::{context_window, display_name, resolve_default, supported_efforts};
use crate::json::{str_of, truthy};
use crate::problem::Problem;

/// Our provider's id, and OpenAI's.
const PROVIDER: &str = "tachyon";
const OPENAI: &str = "openai";
pub(super) const EFFORT_KEY: &str = "model_reasoning_effort";
pub(super) const CATALOG_KEY: &str = "model_catalog_json";
/// Codex's own models have the priorities 1, 2, 3 …: ours stand after them.
const FIRST_PRIORITY: usize = 1000;
/// What Tachyon's models are told about being Codex (OpenAI's instructions are for GPT).
const INSTRUCTIONS: &str = include_str!("codex_instructions.md");

/// Codex's folder: $CODEX_HOME, or ~/.codex.
pub(crate) fn codex_home() -> Option<PathBuf> {
    env_dir("CODEX_HOME").or_else(|| Some(std::env::home_dir()?.join(".codex")))
}

pub(super) fn config_in(dir: &Path) -> PathBuf {
    dir.join("config.toml")
}

/// Variables Codex sets for itself when it starts, over the ones it was started with.
pub(super) fn env_in(dir: &Path) -> PathBuf {
    dir.join(".env")
}

/// Codex's own login.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CodexLogin {
    #[default]
    None,
    ChatGpt,
    ApiKey,
    /// It could not be found out: a Codex that is routed stays routed as it is, and one that is
    /// not is taken for logged out.
    Unsure,
}

/// The login in Codex's auth.json, by the rules Codex reads it with; None: the file is not where
/// it is kept (the system's keychain), and Codex has to be asked (clients/codex.rs). Only
/// whether there is one is looked at: a credential is never kept, logged or passed on.
pub fn codex_login() -> Option<CodexLogin> {
    codex_home().map_or(Some(CodexLogin::None), |dir| login_in(&dir))
}

fn login_in(dir: &Path) -> Option<CodexLogin> {
    let Ok(auth) = stored(&dir.join("auth.json"), |text| serde_json::from_str::<Value>(text).ok()) else { return Some(CodexLogin::Unsure) };
    let auth = auth.unwrap_or_default();
    let filled = |value: &Value| value.as_str().is_some_and(|text| !text.trim().is_empty());
    let mode = str_of(&auth["auth_mode"]).to_lowercase();
    let key = filled(&auth["OPENAI_API_KEY"]);
    let tokens = filled(&auth["tokens"]["access_token"]) || filled(&auth["personal_access_token"]);
    match mode.as_str() {
        "apikey" if key => return Some(CodexLogin::ApiKey),
        "" if key && !filled(&auth["personal_access_token"]) => return Some(CodexLogin::ApiKey),
        "apikey" => {}
        _ if tokens => return Some(CodexLogin::ChatGpt),
        _ => {}
    }
    let Ok(config) = stored(&config_in(dir), |text| Format::Toml.loads(text).ok()) else { return Some(CodexLogin::Unsure) };
    let config = config.unwrap_or_default();
    let store = config.get("cli_auth_credentials_store").map(str_of).unwrap_or_default();
    (!["keyring", "auto"].contains(&store)).then_some(CodexLogin::None)
}

/// Codex keeps its login and models. `own` is the user's value of a key: with another provider
/// or address of theirs, OpenAI's models are not what Codex uses, and it is routed whole.
pub(super) fn keeps_its_models(target: &Target, own: &dyn Fn(&str) -> Value) -> bool {
    let set = |key: &str| own(key).as_str().filter(|value| !value.trim().is_empty()).map(str::to_string);
    let other = set("model_provider").is_some_and(|provider| provider != OPENAI) || set("openai_base_url").is_some();
    matches!(target.codex.login, CodexLogin::ChatGpt | CodexLogin::ApiKey) && !other
}

/// Whether the catalog file is part of the routing, and Codex's own models are in it.
pub(super) enum Catalog {
    /// The proxy adds ours to the list Codex asks OpenAI for.
    None,
    Ours,
    WithTheirs,
}

pub(super) fn catalog_kind(target: &Target, own: &dyn Fn(&str) -> Value) -> Catalog {
    match (keeps_its_models(target, own), target.codex.login) {
        (false, _) => Catalog::Ours,
        // A list of the user's own: Codex does not ask OpenAI for one then.
        (true, CodexLogin::ChatGpt) if own(CATALOG_KEY).as_str().is_none_or(str::is_empty) => Catalog::None,
        (true, _) => Catalog::WithTheirs,
    }
}

/// The keys routing sets in config.toml, besides the default model and effort.
pub(super) fn keys(target: &Target, own: &dyn Fn(&str) -> Value) -> Vec<(String, Value)> {
    let catalog = json!(target.codex.catalog.display().to_string());
    let mut keys = Vec::new();
    if keeps_its_models(target, own) {
        let key = codex_path_key(&target.api_key).map(|key| format!("/{key}")).unwrap_or_default();
        keys.push(("openai_base_url".to_string(), json!(format!("{}/codex{key}", target.url))));
    } else {
        keys.extend([
            ("model_provider".to_string(), json!(PROVIDER)),
            (
                format!("model_providers.{PROVIDER}"),
                json!({"name": "Tachyon", "base_url": format!("{}/v1", target.url), "wire_api": "responses", "experimental_bearer_token": target.key}),
            ),
        ]);
    }
    if !matches!(catalog_kind(target, own), Catalog::None) {
        keys.push((CATALOG_KEY.to_string(), catalog));
    }
    keys
}

/// The proxy's key as a part of the address OpenAI's provider gets (a header cannot be set for
/// it). Not the key itself: Codex shows the address. None: the proxy has no key.
pub fn codex_path_key(api_key: &str) -> Option<String> {
    let hash = Sha256::digest(format!("codex:{api_key}").as_bytes());
    (!api_key.is_empty()).then(|| hash.iter().take(12).map(|b| format!("{b:02x}")).collect())
}

/// The default model for the app's: Codex's own default is not one of ours, so it is always set.
pub(super) fn default_model(target: &Target) -> String {
    slug(&resolve_default(&target.default_model, &target.models))
}

/// "CLAUDE_OPUS_5_5" -> "tachyon/claude-opus-5-5".
fn slug(model: &str) -> String {
    format!("{MODEL_PREFIX}{}", claude_name(model))
}

/// Codex's word for an effort of Tachyon's.
pub(super) fn effort_word(effort: &str) -> &'static str {
    match effort {
        "LIGHT" => "low",
        "MEDIUM" => "medium",
        "VERY_HIGH" => "xhigh",
        "MAX" => "max",
        _ => "high",
    }
}

/// Tachyon's chat models as entries of Codex's model list; `among_others`: OpenAI's stand in
/// the same list, some under the same names.
pub fn codex_models(models: &[String], info: &HashMap<String, Value>, language: &str, among_others: bool) -> Vec<Value> {
    models.iter().enumerate().map(|(i, m)| entry(m, info.get(m), language, among_others, i)).collect()
}

/// One of them. The fields are the ones every Codex since 0.142 needs or knows (an unknown one
/// is ignored, a missing one that a version requires keeps it from starting).
fn entry(model: &str, info: Option<&Value>, language: &str, among_others: bool, index: usize) -> Value {
    let efforts = supported_efforts(model);
    let levels: Vec<Value> = efforts.iter().map(|e| json!({"effort": effort_word(e), "description": display_name(e)})).collect();
    // Codex compacts at 90% of the window, whatever it is told: the window is what the proxy
    // tells every client, well under what Tachyon keeps.
    let window = context_window(model);
    let images = info.is_none_or(|record| truthy(&record["isAcceptingImageInput"]));
    let name = display_name(model);
    json!({
        "slug": slug(model),
        "display_name": if among_others { format!("{name} (Tachyon)") } else { name },
        "description": describe(info, language),
        "default_reasoning_level": efforts.iter().find(|e| **e == "HIGH").or(efforts.last()).map(|e| effort_word(e)),
        "supported_reasoning_levels": levels,
        "shell_type": "unified_exec",
        "visibility": "list",
        "supported_in_api": true,
        "priority": FIRST_PRIORITY + index,
        "availability_nux": null,
        "upgrade": null,
        "base_instructions": INSTRUCTIONS,
        "model_messages": {"instructions_template": INSTRUCTIONS, "instructions_variables": null},
        "supports_reasoning_summaries": true,
        "default_reasoning_summary": "auto",
        "support_verbosity": false,
        "default_verbosity": null,
        "apply_patch_tool_type": "freeform",
        "web_search_tool_type": "text",
        "truncation_policy": {"mode": "tokens", "limit": 10_000},
        "supports_parallel_tool_calls": true,
        "context_window": window,
        "max_context_window": window,
        "effective_context_window_percent": 100,
        "experimental_supported_tools": [],
        "input_modalities": if images { json!(["text", "image"]) } else { json!(["text"]) },
        // Codex lists only its own tools then, and the model searches for those of the MCP servers
        // and of the ChatGPT login's apps (one login had 330: half a million characters a request).
        "supports_search_tool": true,
    })
}

/// The catalog file: ours, after `theirs`.
pub(super) fn catalog(target: &Target, theirs: Vec<Value>) -> String {
    let among_others = !theirs.is_empty();
    let kept = theirs.into_iter().filter(|model| !str_of(&model["slug"]).starts_with(MODEL_PREFIX));
    let mut models: Vec<Value> = kept.chain(codex_models(&target.models, &target.info, target.language, among_others)).collect();
    // Codex takes the first of the list for the default one.
    let default = default_model(target);
    if !among_others && let Some(model) = models.iter_mut().find(|model| model["slug"] == default.as_str()) {
        model["priority"] = json!(1);
    }
    serde_json::to_string(&json!({"models": models})).expect("JSON serializes")
}

/// The catalog file for a Codex that does not know the effort "max" (before 0.142).
pub(super) fn without_max(catalog: &str) -> String {
    let mut list: Value = serde_json::from_str(catalog).unwrap_or_default();
    for model in list["models"].as_array_mut().into_iter().flatten().filter(|model| str_of(&model["slug"]).starts_with(MODEL_PREFIX)) {
        if let Some(levels) = model["supported_reasoning_levels"].as_array_mut() {
            levels.retain(|level| level["effort"] != "max");
        }
    }
    list.to_string()
}

/// Codex's own models for the catalog file: the user's own list, else the one Codex comes with.
pub(super) fn their_models(target: &Target, own: &dyn Fn(&str) -> Value) -> Result<Vec<Value>, Problem> {
    let models = |text: &str| {
        let list: Value = serde_json::from_str(text).ok()?;
        list["models"].as_array().filter(|models| !models.is_empty()).cloned()
    };
    if let Some(path) = own(CATALOG_KEY).as_str().filter(|path| !path.is_empty()) {
        let path = codex_home().unwrap_or_default().join(path);
        let text = std::fs::read_to_string(&path).map_err(|e| Problem::new("file.read").arg("path", path.display()).because(e))?;
        return models(&text).ok_or_else(|| Problem::new("codex.no_models"));
    }
    target.codex.bundled.as_deref().and_then(models).ok_or_else(|| Problem::new("codex.no_models"))
}

/// The app's MCP server as an entry of `mcp_servers`.
pub(super) fn mcp_entry(url: &str, key: Option<&str>, timeout_seconds: u64) -> Value {
    let mut entry = Map::from_iter([
        ("url".to_string(), json!(url)),
        ("tool_timeout_sec".to_string(), json!(timeout_seconds)),
        // Its tools only read.
        ("default_tools_approval_mode".to_string(), json!("approve")),
    ]);
    if let Some(key) = key {
        entry.insert("http_headers".into(), json!({"Authorization": format!("Bearer {key}")}));
    }
    Value::Object(entry)
}

/// What Codex has of its own, and what the catalog file is made with (clients/codex.rs asks the
/// installed Codex for it).
#[derive(Debug, Clone, Default)]
pub struct CodexOwn {
    pub login: CodexLogin,
    /// The model list Codex comes with, as it prints it (only asked for with an API key).
    pub bundled: Option<String>,
    /// The installed programs, which have to be able to read the catalog file.
    pub engines: Vec<PathBuf>,
    /// Where the catalog file is; the router fills it in.
    pub(super) catalog: PathBuf,
}

impl CodexOwn {
    pub fn new(login: CodexLogin, bundled: Option<String>, engines: Vec<PathBuf>) -> Self {
        Self { login, bundled, engines, catalog: PathBuf::new() }
    }
}

#[cfg(test)]
mod tests;
