//! Keeping Claude Code's requests to the MCP server out of a proxy. It sends them through the proxy
//! its environment names, the company's too, which does not reach this computer. While the search
//! is registered in it, NO_PROXY in its settings.json names this computer beside what the user has
//! there; taken back when it is not registered any more. Knowledge MCP does it so. Tachyon to
//! API does the same with its routing, and takes back what the other app has left at its start.

use std::path::Path;

use crate::config_files::{absent, dumps, get, loads, read, set, write};
use crate::problem::Problem;
use serde_json::{Map, Value};

/// What there is to take back, in the folder of the shared settings (config.rs).
pub const FILE: &str = "no-proxy.json";

/// One variable on Windows, two elsewhere; Claude Code's parts read one or the other.
const KEYS: [&str; 2] = ["env.NO_PROXY", "env.no_proxy"];
const HERE: [&str; 2] = ["localhost", "127.0.0.1"];

fn entries(list: &str) -> impl Iterator<Item = &str> {
    list.split(|c: char| c == ',' || c.is_whitespace()).filter(|entry| !entry.is_empty())
}

fn failed(what: &str, path: &Path, error: impl std::fmt::Display) -> Problem {
    Problem::new(what).arg("path", path.display()).because(error)
}

fn settings_of(file: &Path) -> Result<Map<String, Value>, Problem> {
    match read(file).map_err(|e| failed("file.read", file, e))? {
        Some(text) => loads(&text).map_err(|e| Problem::new("file.parse").arg("path", file.display()).within(e)),
        None => Ok(Map::new()),
    }
}

/// Name this computer (and `host`, where the server listens) in `settings`. `undo`: a file that
/// keeps what was there before. `environment`: what the user's environment has, which the setting
/// takes the place of. True when `settings` changed.
pub fn add(settings: &Path, undo: &Path, host: &str, environment: &[String]) -> Result<bool, Problem> {
    let mut data = settings_of(settings)?;
    let mut wanted: Vec<String> = Vec::new();
    let now: Vec<Value> = KEYS.iter().map(|key| get(&data, key)).collect();
    let theirs = now.iter().filter_map(Value::as_str).chain(environment.iter().map(String::as_str));
    for entry in theirs.flat_map(entries).chain(HERE).chain([host]) {
        if !wanted.iter().any(|known| known.eq_ignore_ascii_case(entry)) {
            wanted.push(entry.into());
        }
    }
    let complete = |value: &Value| value.as_str().is_some_and(|list| HERE.iter().chain([&host]).all(|here| entries(list).any(|entry| entry.eq_ignore_ascii_case(here))));
    if now.iter().all(complete) {
        return Ok(false);
    }
    let ours = Value::String(wanted.join(","));
    // What the user had, not what an earlier address of the app made of it.
    let before = match std::fs::read_to_string(undo).ok().and_then(|text| loads(&text).ok()) {
        Some(kept) => kept,
        None => KEYS.iter().zip(&now).map(|(key, value)| (key.to_string(), value.clone())).collect(),
    };
    let mut kept: Map<String, Value> = KEYS.iter().filter_map(|key| Some((key.to_string(), before.get(*key)?.clone()))).collect();
    kept.insert("ours".into(), ours.clone());
    write(undo, &dumps(&kept)).map_err(|e| failed("file.write", undo, e))?;
    KEYS.iter().for_each(|key| set(&mut data, key, &ours));
    write(settings, &dumps(&data)).map_err(|e| failed("file.write", settings, e))?;
    Ok(true)
}

/// Take back what `add` wrote; a value changed since is the user's own and stays.
pub fn remove(settings: &Path, undo: &Path) -> Result<bool, Problem> {
    let Some(kept) = std::fs::read_to_string(undo).ok().and_then(|text| loads(&text).ok()) else { return Ok(false) };
    let mut data = settings_of(settings)?;
    let mut changed = false;
    for key in KEYS {
        if get(&data, key) == kept["ours"] {
            set(&mut data, key, kept.get(key).unwrap_or(&absent()));
            changed = true;
        }
    }
    if changed {
        write(settings, &dumps(&data)).map_err(|e| failed("file.write", settings, e))?;
    }
    let _ = std::fs::remove_file(undo);
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::temp_dir;
    use serde_json::json;

    #[test]
    fn this_computer_is_added_and_taken_back() {
        let dir = temp_dir("no-proxy");
        let (settings, undo) = (dir.join("settings.json"), dir.join("undo.json"));
        write(&settings, "{\n  \"model\": \"opus\",\n  \"env\": {\n    \"NO_PROXY\": \"intra.example\"\n  }\n}\n").unwrap();
        assert!(add(&settings, &undo, "127.0.0.1", &["corp.example, localhost".into()]).unwrap());
        let list = "intra.example,corp.example,localhost,127.0.0.1";
        assert_eq!(settings_of(&settings).unwrap()["env"], json!({"NO_PROXY": list, "no_proxy": list}));
        assert!(!add(&settings, &undo, "127.0.0.1", &[]).unwrap()); // has them all
        assert!(add(&settings, &undo, "192.0.2.1", &[]).unwrap()); // listens elsewhere now

        assert!(remove(&settings, &undo).unwrap());
        assert_eq!(settings_of(&settings).unwrap(), *json!({"model": "opus", "env": {"NO_PROXY": "intra.example"}}).as_object().unwrap());
        assert!(!remove(&settings, &undo).unwrap() && !undo.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn what_the_user_changed_since_stays() {
        let dir = temp_dir("no-proxy-theirs");
        let (settings, undo) = (dir.join("settings.json"), dir.join("undo.json"));
        assert!(add(&settings, &undo, "localhost", &[]).unwrap()); // no file yet
        let mut data = settings_of(&settings).unwrap();
        set(&mut data, KEYS[0], &json!("mine"));
        write(&settings, &dumps(&data)).unwrap();
        assert!(remove(&settings, &undo).unwrap());
        assert_eq!(settings_of(&settings).unwrap()["env"], json!({"NO_PROXY": "mine"}));
        let _ = std::fs::remove_dir_all(dir);
    }
}
