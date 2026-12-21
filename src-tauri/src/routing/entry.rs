//! One routed client's config file: the keys routing sets in it, and what the state file keeps
//! to undo them (`Entry`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::problem::Problem;

use super::claude::{
    self, claude_effort, claude_model, follow_default_effort, follow_default_model, EFFORT_KEY, PICKER_PREFIX,
};
use super::files::{absent, dumps, get, loads, read, set, write};
use super::{opencode, opencode_service};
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
    /// Put back on a key-level restore only while they hold a tachyon/ picker id: /model saves
    /// the picked row as the default model, which would break sessions once routing is off.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub(super) picked: Map<String, Value>,
    /// The Claude Code default model we set (see claude_model); None = we left `model` alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) model: Option<String>,
    /// The Claude Code effortLevel we set (see claude_effort). None = routed by a version that
    /// did not set it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) effort: Option<Followed>,
    /// Not the client's routing, only what it is told about proxies. Claude Code: it is not
    /// routed, and only the keys that keep this PC out of a proxy are set (Router::apply_local).
    /// OpenCode: its background service's settings (opencode_service.rs).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) local: bool,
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

impl Entry {
    /// The proxy keys of ours that hold a proxy the user wrote into the file (`data`) since we
    /// last wrote it: theirs from now on. A refresh writes neither the proxy the system finds
    /// nor "no proxy" over them (restore leaves every key in that is no longer ours).
    fn taken_over(&self, data: &Map<String, Value>) -> Vec<&'static str> {
        let ours = loads(&self.written).unwrap_or_default();
        let theirs = |key: &&str| {
            let now = get(data, key);
            self.saved.contains_key(*key) && now != absent() && now != get(&ours, key)
        };
        claude::PROXY_KEYS.into_iter().filter(theirs).collect()
    }

    /// The file already says what we would write (it need not be written at all).
    pub(super) fn changes_nothing(&self) -> bool {
        let before = self.original.as_deref().map_or(Ok(Map::new()), loads);
        before.is_ok_and(|data| dumps(&data) == self.written)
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
        let mut data = match current.as_deref().map(loads).transpose() {
            Ok(data) => data.unwrap_or_default(),
            Err(e) => {
                log::warn!("cannot refresh {} config {} ({e})", client.name(), self.path.display());
                return false;
            }
        };
        for key in self.taken_over(&data) {
            self.saved.shift_remove(key); // the others stay in the order restore puts them back in
        }
        let own = |key: &str| self.saved.get(key).cloned().unwrap_or_else(|| get(&data, key));
        for (key, value) in changes(client, target, self.local, &own, &data) {
            // Per-model keys come and go with the model list: keep the user's value of a
            // new one, so restore can put it back.
            if !self.saved.contains_key(&key) {
                self.saved.insert(key.clone(), get(&data, &key));
            }
            set(&mut data, &key, &value);
        }
        if client == Client::ClaudeCode && !self.local {
            follow_default_model(&mut data, self, target, force.model);
            follow_default_effort(&mut data, self, target, force.effort);
        }
        let written = dumps(&data);
        if current.as_deref() == Some(written.as_str()) {
            return false;
        }
        // If someone else edited the file since we wrote it, restoring the original bytes
        // would drop their edit, so from now on only our keys get reverted.
        self.exact = self.exact && current.as_deref() == Some(self.written.as_str());
        self.written = written;
        true
    }
}

/// The state entry for routing `client` through `path` (nothing is written yet). `local`: see
/// Entry::local.
pub(super) fn prepare(client: Client, path: &Path, target: &Target, local: bool) -> Result<Entry, Problem> {
    let original = read(path).map_err(|e| Problem::new("file.read").arg("path", path.display()).because(e))?;
    let mut data = match &original {
        Some(text) => loads(text).map_err(|e| Problem::new("file.parse").arg("path", path.display()).within(e))?,
        None => Map::new(),
    };
    let changes = changes(client, target, local, &|key| get(&data, key), &data);
    let saved = changes.iter().map(|(key, _)| (key.clone(), get(&data, key))).collect();
    let mut picked = Map::new();
    let mut model = None;
    let mut effort = None;
    if client == Client::ClaudeCode && !local {
        picked.insert("model".into(), get(&data, "model"));
        model = claude_model(target);
        effort = Some(Followed { ours: claude_effort(&target.default_effort).into(), before: get(&data, EFFORT_KEY) });
    }
    for (key, value) in &changes {
        set(&mut data, key, value);
    }
    if let Some(model) = &model {
        set(&mut data, "model", &json!(model));
    }
    if let Some(effort) = &effort {
        set(&mut data, EFFORT_KEY, &json!(effort.ours));
    }
    let written = dumps(&data);
    Ok(Entry { path: path.to_path_buf(), original, saved, picked, model, effort, local, written, exact: true })
}

pub(super) fn restore_logged(client: Client, entry: &Entry) -> Result<(), Problem> {
    let result = restore_one(entry);
    match &result {
        Ok(()) => log::info!("restored {} config {}", client.name(), entry.path.display()),
        Err(e) => log::error!("failed to restore {} config {}: {e}", client.name(), entry.path.display()),
    }
    result
}

fn restore_one(entry: &Entry) -> Result<(), Problem> {
    let path = &entry.path;
    let failed = |key: &str| Problem::new(key).arg("path", path.display());
    let current = read(path).map_err(|e| failed("file.read").because(e))?;
    if current.as_deref() == entry.original.as_deref() {
        // The file never got our keys (the app was killed between saving the state and writing
        // it): writing it again would only cost it its comments and layout.
        return Ok(());
    }
    if entry.exact && current.as_deref() == Some(entry.written.as_str()) {
        return match &entry.original {
            None => std::fs::remove_file(path).map_err(|e| failed("file.delete").because(e)),
            Some(original) => write(path, original).map_err(|e| failed("file.write").because(e)),
        };
    }
    let Some(current) = current else {
        return Ok(()); // deleted meanwhile; nothing of ours left
    };
    let mut data = loads(&current).map_err(|e| failed("file.parse").within(e))?;
    // Key by key, and only the keys that still hold what we wrote: one that was changed since
    // (by hand while the app was not running, say) is the user's now and stays as it is. Except
    // a value that names a model of ours, which nothing can use once the routing is off.
    // What we wrote always parses; if it did not, every key is put back, as before.
    let ours = loads(&entry.written).ok();
    for (key, value) in &entry.saved {
        let now = get(&data, key);
        if ours.as_ref().is_none_or(|ours| now == get(ours, key)) || names_our_model(&now) {
            set(&mut data, key, value);
        }
    }
    for (key, value) in &entry.picked {
        if names_our_model(&get(&data, key)) {
            set(&mut data, key, value);
        }
    }
    if let Some(effort) = &entry.effort
        && get(&data, EFFORT_KEY) == json!(effort.ours)
    {
        set(&mut data, EFFORT_KEY, &effort.before);
    }
    write(path, &dumps(&data)).map_err(|e| failed("file.write").because(e))
}

/// "tachyon/…": a /model row of Claude Code, or a model of OpenCode's Tachyon provider.
fn names_our_model(value: &Value) -> bool {
    value.as_str().is_some_and(|v| v.to_lowercase().starts_with(PICKER_PREFIX))
}

/// The keys routing sets in the client's config file, with their values (see claude::keys for
/// the rest).
fn changes(client: Client, target: &Target, local: bool, own: &dyn Fn(&str) -> Value, data: &Map<String, Value>) -> Vec<(String, Value)> {
    match client {
        Client::ClaudeCode => claude::keys(target, local, own, data),
        Client::Opencode if local => opencode_service::keys(target, own, data),
        Client::Opencode => opencode::keys(target),
    }
}
