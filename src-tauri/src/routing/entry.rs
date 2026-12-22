//! One routed client's config file: the keys routing sets in it, and what the state file keeps
//! to undo them (`Entry`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::problem::Problem;

use super::codex::CodexLogin;
use super::claude::{self, claude_effort, claude_model, PICKER_PREFIX};
use super::files::{absent, get, read, set, write};
use super::formats::Format;
use super::{codex, opencode, opencode_service};
use super::{Client, Force, Target};

/// What the state file keeps per routed client.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Entry {
    pub(super) path: PathBuf,
    /// The file before routing; None = it did not exist.
    original: Option<String>,
    /// The previous value of each key we set (absent() = it did not exist). Put back on a
    /// key-level restore only while the key still holds what we wrote (see restore_one).
    pub(super) saved: Map<String, Value>,
    /// Put back on a key-level restore only while `model` holds a tachyon/ picker id: /model saves
    /// the picked row as the default model (Codex: with its effort), which would break sessions
    /// once routing is off.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub(super) picked: Map<String, Value>,
    /// The default model we set (see Defaults); None = we left `model` alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) model: Option<String>,
    /// The default effort we set (see Defaults). None = we did not, or routed by a version that
    /// did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) effort: Option<Followed>,
    /// Not the client's routing, only what it is told about proxies. Claude Code: it is not
    /// routed, and only the keys that keep this PC out of a proxy are set (Router::apply_local).
    /// OpenCode: its background service's settings (opencode_service.rs); Codex: its `.env`, by
    /// the same rules.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) local: bool,
    /// The client keeps its own models, with its own login (claude::keeps_its_models,
    /// codex::keeps_its_models): only Tachyon's models are added, and its default model and
    /// effort are left alone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) mixed: bool,
    /// What we last wrote.
    pub(super) written: String,
    /// False once someone else edited the file while routed: then only our keys are reverted.
    #[serde(default = "yes")]
    exact: bool,
}

fn yes() -> bool {
    true
}

/// A key we keep at our value only while nobody else changes it: put back on a key-level
/// restore only while it still holds ours, so e.g. a level saved with /effort is kept.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Followed {
    pub(super) ours: String,
    /// absent() = the key did not exist.
    pub(super) before: Value,
}

/// The default model and effort a client gets while it is routed whole: they follow the app's
/// for as long as they hold what we wrote.
struct Defaults {
    /// None: what the client uses anyway.
    model: Option<String>,
    effort: &'static str,
}

/// None: the client has no such keys of its own (OpenCode's default model is one of opencode::keys).
fn defaults(client: Client, target: &Target) -> Option<Defaults> {
    match client {
        Client::ClaudeCode => Some(Defaults { model: claude_model(target), effort: claude_effort(&target.default_effort) }),
        Client::Codex => Some(Defaults { model: Some(codex::default_model(target)), effort: codex::effort_word(&target.default_effort) }),
        Client::Opencode => None,
    }
}

/// The client's key for its default effort.
fn effort_key(client: Client) -> &'static str {
    if client == Client::Codex { codex::EFFORT_KEY } else { claude::EFFORT_KEY }
}

/// The client is logged in to its own provider and keeps its own models.
fn keeps_its_models(client: Client, target: &Target, own: &dyn Fn(&str) -> Value) -> bool {
    match client {
        Client::ClaudeCode => claude::keeps_its_models(target, own),
        Client::Codex => codex::keeps_its_models(target, own),
        Client::Opencode => false,
    }
}

impl Entry {
    fn format(&self) -> Format {
        Format::of(&self.path)
    }

    /// The user's value of a key: what it was before we set it, else what the file (`data`) has.
    pub(super) fn own(&self, data: &Map<String, Value>, key: &str) -> Value {
        self.saved.get(key).cloned().unwrap_or_else(|| get(data, key))
    }

    /// The keys we set, with what the file holds now.
    pub(super) fn written_keys(&self) -> Map<String, Value> {
        self.format().loads(&self.written).unwrap_or_default()
    }

    /// The proxy keys of ours that hold a proxy the user wrote into the file (`data`) since we
    /// last wrote it: theirs from now on. A refresh writes neither the proxy the system finds
    /// nor "no proxy" over them (restore leaves every key in that is no longer ours).
    fn taken_over(&self, data: &Map<String, Value>) -> Vec<&'static str> {
        let ours = self.written_keys();
        let theirs = |key: &&str| {
            let now = get(data, key);
            self.saved.contains_key(*key) && now != absent() && now != get(&ours, key)
        };
        claude::PROXY_KEYS.into_iter().filter(theirs).collect()
    }

    /// The keys that hold the user's part next to ours (claude::SHARED_KEYS) and were edited since
    /// we wrote them, with the user's part of what the file (`data`) has now.
    fn edited_parts(&self, client: Client, data: &Map<String, Value>) -> Vec<(&'static str, Value)> {
        if client != Client::ClaudeCode || !self.mixed {
            return Vec::new();
        }
        let ours = self.written_keys();
        let edited = |key: &'static str| {
            let now = get(data, key);
            (now != get(&ours, key)).then(|| (key, claude::their_part(key, &now)))
        };
        claude::SHARED_KEYS.into_iter().filter_map(edited).collect()
    }

    /// `target` with the login this client was routed for: refreshing with it changes the
    /// address, the key and the models, but not what the client keeps of its own.
    pub(super) fn as_routed(&self, client: Client, target: &Target) -> Target {
        let mut target = target.clone();
        match client {
            Client::ClaudeCode => target.claude.login = self.mixed,
            Client::Codex if !self.mixed => target.codex.login = CodexLogin::None,
            Client::Codex if self.saved.contains_key(codex::CATALOG_KEY) => target.codex.login = CodexLogin::ApiKey,
            Client::Codex => target.codex.login = CodexLogin::ChatGpt,
            Client::Opencode => {}
        }
        target
    }

    /// The file already says what we would write (it need not be written at all).
    pub(super) fn changes_nothing(&self) -> bool {
        let before = self.original.as_deref().map_or(Ok(Map::new()), |text| self.format().loads(text));
        before.is_ok_and(|data| self.format().dumps(self.original.as_deref(), &data) == self.written)
    }

    /// Follow `target` (see Router::refresh): `written` becomes the file's new text. False if the
    /// file stays as it is or cannot be read (logged).
    pub(super) fn refresh(&mut self, client: Client, target: &Target, force: Force) -> bool {
        let current = match read(&self.path) {
            Ok(current) => current,
            Err(e) => {
                log::warn!("cannot refresh {} config {} ({e})", client.name(), self.path.display());
                return false;
            }
        };
        let mut data = match current.as_deref().map(|text| self.format().loads(text)).transpose() {
            Ok(data) => data.unwrap_or_default(),
            Err(e) => {
                log::warn!("cannot refresh {} config {} ({e})", client.name(), self.path.display());
                return false;
            }
        };
        for key in self.taken_over(&data) {
            self.saved.shift_remove(key); // the others stay in the order restore puts them back in
        }
        for (key, theirs) in self.edited_parts(client, &data) {
            self.saved.insert(key.into(), theirs);
        }
        let own = |key: &str| self.own(&data, key);
        let changes = changes(client, target, self.local, &own, &data);
        // Codex: another kind of login may need other keys, too.
        let others = client == Client::Codex && (changes.len() != self.saved.len() || changes.iter().any(|(key, _)| !self.saved.contains_key(key)));
        if !self.local && (others || keeps_its_models(client, target, &own) != self.mixed) {
            return self.route_anew(client, target, current.as_deref());
        }
        for (key, value) in changes {
            // Per-model keys come and go with the model list: keep the user's value of a
            // new one, so restore can put it back.
            if !self.saved.contains_key(&key) {
                self.saved.insert(key.clone(), get(&data, &key));
            }
            set(&mut data, &key, &value);
        }
        if !self.local && !self.mixed && let Some(defaults) = defaults(client, target) {
            self.follow_default_model(&mut data, defaults.model, force.model);
            self.follow_default_effort(&mut data, effort_key(client), defaults.effort, force.effort);
        }
        let written = self.format().dumps(current.as_deref(), &data);
        if current.as_deref() == Some(written.as_str()) {
            return false;
        }
        // If someone else edited the file since we wrote it, restoring the original bytes
        // would drop their edit, so from now on only our keys get reverted.
        self.exact = self.exact && current.as_deref() == Some(self.written.as_str());
        self.written = written;
        true
    }

    /// See Router::refresh.
    fn follow_default_model(&mut self, data: &mut Map<String, Value>, model: Option<String>, force: bool) {
        let ours = self.model.as_ref().is_some_and(|model| get(data, "model") == json!(model));
        if !force && !ours {
            return;
        }
        self.model = model;
        let value = match &self.model {
            Some(model) => json!(model),
            None => self.picked.get("model").cloned().unwrap_or_else(absent), // the client's own
        };
        set(data, "model", &value);
    }

    /// See Router::refresh.
    fn follow_default_effort(&mut self, data: &mut Map<String, Value>, key: &str, ours: &str, force: bool) {
        match &mut self.effort {
            Some(effort) => {
                if !force && get(data, key) != json!(effort.ours) {
                    return;
                }
                effort.ours = ours.into();
            }
            None => self.effort = Some(Followed { ours: ours.into(), before: get(data, key) }),
        }
        set(data, key, &json!(ours));
    }

    /// The client's login came or went since it was routed (keeps_its_models): the keys
    /// to set are others now, so it is routed anew from what the user has in the file (`current`
    /// with our keys undone). `written` becomes the file's new text; false if that cannot be
    /// worked out (logged).
    fn route_anew(&mut self, client: Client, target: &Target, current: Option<&str>) -> bool {
        let theirs = match undone(client, self, current) {
            Ok(Undone::Untouched) => current.map(str::to_string),
            Ok(Undone::Gone) => None,
            Ok(Undone::Text(text)) => Some(text),
            Err(e) => {
                log::warn!("cannot route {} anew ({e})", client.name());
                return false;
            }
        };
        match prepare_from(client, &self.path, theirs, target, false) {
            Ok(entry) => {
                let how = if entry.mixed { "it has a login of its own now and keeps its own models" } else { "it has no login of its own any more" };
                log::info!("{} is routed anew: {how}", client.name());
                *self = entry;
                true
            }
            Err(e) => {
                log::warn!("cannot route {} anew ({e})", client.name());
                false
            }
        }
    }
}

/// The state entry for routing `client` through `path` (nothing is written yet). `local`: see
/// Entry::local.
pub(super) fn prepare(client: Client, path: &Path, target: &Target, local: bool) -> Result<Entry, Problem> {
    let original = read(path).map_err(|e| Problem::new("file.read").arg("path", path.display()).because(e))?;
    prepare_from(client, path, original, target, local)
}

/// `prepare` for a file that holds `original` (None: there is none).
fn prepare_from(client: Client, path: &Path, original: Option<String>, target: &Target, local: bool) -> Result<Entry, Problem> {
    let format = Format::of(path);
    let mut data = match &original {
        Some(text) => format.loads(text).map_err(|e| Problem::new("file.parse").arg("path", path.display()).within(e))?,
        None => Map::new(),
    };
    let changes = changes(client, target, local, &|key| get(&data, key), &data);
    let saved = changes.iter().map(|(key, _)| (key.clone(), get(&data, key))).collect();
    let mut picked = Map::new();
    let mut model = None;
    let mut effort = None;
    let mixed = !local && keeps_its_models(client, target, &|key| get(&data, key));
    let defaults = defaults(client, target).filter(|_| !local);
    let effort_key = effort_key(client);
    if defaults.is_some() {
        picked.insert("model".into(), get(&data, "model"));
    }
    if client == Client::Codex && !local {
        picked.insert(effort_key.into(), get(&data, effort_key)); // its /model saves both
    }
    if let Some(defaults) = defaults.filter(|_| !mixed) {
        model = defaults.model;
        effort = Some(Followed { ours: defaults.effort.into(), before: get(&data, effort_key) });
    }
    for (key, value) in &changes {
        set(&mut data, key, value);
    }
    if let Some(model) = &model {
        set(&mut data, "model", &json!(model));
    }
    if let Some(effort) = &effort {
        set(&mut data, effort_key, &json!(effort.ours));
    }
    let written = format.dumps(original.as_deref(), &data);
    Ok(Entry { path: path.to_path_buf(), original, saved, picked, model, effort, local, mixed, written, exact: true })
}

pub(super) fn restore_logged(client: Client, entry: &Entry) -> Result<(), Problem> {
    let result = restore_one(client, entry);
    match &result {
        Ok(()) => log::info!("restored {} config {}", client.name(), entry.path.display()),
        Err(e) => log::error!("failed to restore {} config {}: {e}", client.name(), entry.path.display()),
    }
    result
}

fn restore_one(client: Client, entry: &Entry) -> Result<(), Problem> {
    let path = &entry.path;
    let failed = |key: &str| Problem::new(key).arg("path", path.display());
    let current = read(path).map_err(|e| failed("file.read").because(e))?;
    match undone(client, entry, current.as_deref())? {
        Undone::Untouched => Ok(()),
        Undone::Gone => std::fs::remove_file(path).map_err(|e| failed("file.delete").because(e)),
        Undone::Text(text) => write(path, &text).map_err(|e| failed("file.write").because(e)),
    }
}

/// The file once its routing is undone.
enum Undone {
    /// As it is now.
    Untouched,
    /// There was none before the routing.
    Gone,
    Text(String),
}

/// What the file that holds `current` (None: there is none) is to hold once `entry` is undone.
fn undone(client: Client, entry: &Entry, current: Option<&str>) -> Result<Undone, Problem> {
    let failed = |key: &str| Problem::new(key).arg("path", entry.path.display());
    if current == entry.original.as_deref() {
        // The file never got our keys (the app was killed between saving the state and writing
        // it): writing it again would only cost it its comments and layout.
        return Ok(Undone::Untouched);
    }
    if entry.exact && current == Some(entry.written.as_str()) {
        return Ok(entry.original.clone().map_or(Undone::Gone, Undone::Text));
    }
    let Some(current) = current else {
        return Ok(Undone::Untouched); // deleted meanwhile; nothing of ours left
    };
    let format = entry.format();
    let mut data = format.loads(current).map_err(|e| failed("file.parse").within(e))?;
    // Key by key, and only the keys that still hold what we wrote: one that was changed since
    // (by hand while the app was not running, say) is the user's now and stays as it is. Except
    // a value that names a model of ours, which nothing can use once the routing is off.
    // What we wrote always parses; if it did not, every key is put back, as before.
    let ours = format.loads(&entry.written).ok();
    for (key, value) in &entry.saved {
        let now = get(&data, key);
        if ours.as_ref().is_none_or(|ours| now == get(ours, key)) || names_our_model(&now) {
            set(&mut data, key, value);
        }
    }
    for (key, theirs) in entry.edited_parts(client, &data) {
        set(&mut data, key, &theirs);
    }
    if names_our_model(&get(&data, "model")) {
        entry.picked.iter().for_each(|(key, value)| set(&mut data, key, value));
    }
    let effort_key = effort_key(client);
    if let Some(effort) = &entry.effort
        && get(&data, effort_key) == json!(effort.ours)
    {
        set(&mut data, effort_key, &effort.before);
    }
    Ok(Undone::Text(format.dumps(Some(current), &data)))
}

/// "tachyon/…": a /model row of Claude Code or Codex, or a model of OpenCode's Tachyon provider.
fn names_our_model(value: &Value) -> bool {
    value.as_str().is_some_and(|v| v.to_lowercase().starts_with(PICKER_PREFIX))
}

/// The keys routing sets in the client's config file, with their values (see claude::keys for
/// the rest).
fn changes(client: Client, target: &Target, local: bool, own: &dyn Fn(&str) -> Value, data: &Map<String, Value>) -> Vec<(String, Value)> {
    match client {
        Client::ClaudeCode => claude::keys(target, local, own, data),
        // Codex leaves this PC out of a proxy by itself, as OpenCode does, and takes one from the
        // same kind of place.
        Client::Codex | Client::Opencode if local => opencode_service::keys(target, own, data),
        Client::Codex => codex::keys(target, own),
        Client::Opencode => opencode::keys(target),
    }
}
