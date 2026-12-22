//! The text of a client's config file, whatever it is written in, as the JSON object the routing
//! works on, and back. JSON is written anew; Codex's TOML and `.env` are edited where they
//! stand: the user's comments, order and layout stay.

use std::path::Path;

use serde_json::{json, Map, Value};
use toml_edit::{DocumentMut, Item, Table, TableLike};

use super::files;
use crate::problem::Problem;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Format {
    /// Claude Code's and OpenCode's (comments and trailing commas are read too).
    Json,
    /// Codex's config.toml.
    Toml,
    /// Codex's `.env`: its lines are the object's "env".
    Env,
}

impl Format {
    pub(super) fn of(path: &Path) -> Format {
        match path.extension().and_then(|extension| extension.to_str()) {
            Some("toml") => Format::Toml,
            _ if path.file_name().is_some_and(|name| name == ".env") => Format::Env,
            _ => Format::Json,
        }
    }

    pub(super) fn loads(self, text: &str) -> Result<Map<String, Value>, Problem> {
        match self {
            Format::Json => files::loads(text),
            Format::Toml => Ok(object(document(text)?.as_table())),
            Format::Env => {
                let vars: Map<String, Value> = text.lines().filter_map(assignment).map(|(name, value)| (name.into(), json!(value))).collect();
                Ok(if vars.is_empty() { Map::new() } else { Map::from_iter([("env".to_string(), Value::Object(vars))]) })
            }
        }
    }

    /// The text of `data`; `base`: the file it was read from (None: there is none).
    pub(super) fn dumps(self, base: Option<&str>, data: &Map<String, Value>) -> String {
        match self {
            Format::Json => files::dumps(data),
            Format::Toml => {
                // What was read parsed; a base that does not is written anew.
                let mut document = document(base.unwrap_or_default()).unwrap_or_default();
                reconcile(document.as_table_mut(), data);
                let text = document.to_string();
                // toml_edit writes "\n"; in a file with "\r\n" the new lines get it too.
                if base.is_some_and(|base| base.contains("\r\n")) { text.replace("\r\n", "\n").replace('\n', "\r\n") } else { text }
            }
            Format::Env => env_text(base.unwrap_or_default(), data.get("env").and_then(Value::as_object).unwrap_or(&Map::new())),
        }
    }
}

fn document(text: &str) -> Result<DocumentMut, Problem> {
    text.trim_start_matches('\u{feff}').parse().map_err(Problem::error)
}

fn object(table: &dyn TableLike) -> Map<String, Value> {
    table.iter().filter(|(_, item)| !item.is_none()).map(|(key, item)| (key.to_string(), json_of(item))).collect()
}

fn json_of(item: &Item) -> Value {
    if let Some(table) = item.as_table_like() {
        return Value::Object(object(table));
    }
    if let Some(tables) = item.as_array_of_tables() {
        return tables.iter().map(|table| Value::Object(object(table))).collect();
    }
    item.as_value().map_or(Value::Null, json_of_value)
}

fn json_of_value(value: &toml_edit::Value) -> Value {
    use toml_edit::Value as Toml;
    match value {
        Toml::String(text) => json!(text.value()),
        Toml::Integer(number) => json!(number.value()),
        Toml::Float(number) => json!(number.value()),
        Toml::Boolean(on) => json!(on.value()),
        Toml::Datetime(time) => json!(time.value().to_string()),
        Toml::Array(list) => list.iter().map(json_of_value).collect(),
        Toml::InlineTable(table) => Value::Object(object(table)),
    }
}

/// Make `table` say what `data` does, touching only what differs.
fn reconcile(table: &mut dyn TableLike, data: &Map<String, Value>) {
    let gone: Vec<String> = table.iter().filter(|(key, item)| !item.is_none() && !data.contains_key(*key)).map(|(key, _)| key.to_string()).collect();
    for key in gone {
        table.remove(&key);
    }
    for (key, value) in data {
        match (table.get_mut(key), value) {
            (Some(item), value) if !item.is_none() && json_of(item) == *value => {}
            (Some(item), Value::Object(fields)) if item.is_table_like() => reconcile(item.as_table_like_mut().expect("just looked"), fields),
            // The comment behind a value stays with it.
            (Some(Item::Value(old)), value) if !value.is_object() => {
                let mut new = toml_of(value);
                *new.decor_mut() = old.decor().clone();
                *old = new;
            }
            _ => {
                table.insert(key, item_of(value));
            }
        }
    }
}

/// A new entry: an object is a table of its own ("[model_providers.tachyon]").
fn item_of(value: &Value) -> Item {
    let Value::Object(fields) = value else { return Item::Value(toml_of(value)) };
    let mut table = Table::new();
    for (key, value) in fields {
        table.insert(key, item_of(value));
    }
    // No header of its own for a table that only holds others.
    table.set_implicit(!fields.is_empty() && fields.values().all(Value::is_object));
    Item::Table(table)
}

fn toml_of(value: &Value) -> toml_edit::Value {
    match value {
        Value::Bool(on) => (*on).into(),
        Value::Number(number) => number.as_i64().map_or_else(|| number.as_f64().unwrap_or_default().into(), Into::into),
        Value::String(text) => text.as_str().into(),
        Value::Array(list) => toml_edit::Value::Array(list.iter().map(toml_of).collect()),
        Value::Object(fields) => {
            let mut table = toml_edit::InlineTable::new();
            fields.iter().for_each(|(key, value)| {
                table.insert(key, toml_of(value));
            });
            table.into()
        }
        Value::Null => "".into(), // TOML has none; never written by the routing
    }
}

/// "NAME=value" of a `.env` line, its quotes and a comment behind it taken off.
fn assignment(line: &str) -> Option<(&str, String)> {
    let line = line.trim().trim_start_matches('\u{feff}');
    let (name, value) = line.strip_prefix("export ").unwrap_or(line).split_once('=')?;
    let name = name.trim();
    if name.is_empty() || name.starts_with('#') {
        return None;
    }
    let value = value.trim();
    let value = match value.chars().next() {
        Some(quote @ ('"' | '\'')) => value[1..].split(quote).next().unwrap_or_default(),
        _ => value.split(" #").next().unwrap_or_default().trim_end(),
    };
    Some((name, value.to_string()))
}

/// The lines of `base` with the variables of `vars`: a changed one in its place, a new one at the
/// end; every other line as it is.
fn env_text(base: &str, vars: &Map<String, Value>) -> String {
    let end = if base.contains("\r\n") { "\r\n" } else { "\n" };
    let write = |name: &str, value: &str| match value.contains([' ', '#', '"', '\'', '$', '\\']) {
        true => format!("{name}='{}'", value.replace('\'', "")),
        false => format!("{name}={value}"),
    };
    let mut text = String::new();
    let mut seen: Vec<&str> = Vec::new();
    for line in base.lines() {
        let line = match assignment(line) {
            None => line.to_string(),
            Some((name, before)) => {
                let Some(now) = vars.get(name).and_then(Value::as_str) else { continue };
                seen.push(name);
                if now == before { line.to_string() } else { write(name, now) }
            }
        };
        text.push_str(&line);
        text.push_str(end);
    }
    for (name, value) in vars.iter().filter(|(name, _)| !seen.contains(&name.as_str())) {
        text.push_str(&write(name, value.as_str().unwrap_or_default()));
        text.push_str(end);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::files::{absent, get, set};

    const THEIRS: &str = "# mine\nmodel = \"gpt-6.1-sol\" # the good one\nwhen = 2026-12-01\n\n[features]\nmemories = true\n\n# servers\n[mcp_servers.docs]\nurl = \"https://x\"\nargs = [\"a\", 1]\n\n[projects.'c:\\a.b']\ntrust_level = \"trusted\"\n";

    fn edited(format: Format, base: &str, changes: &[(&str, Value)]) -> String {
        let mut data = format.loads(base).unwrap();
        for (key, value) in changes {
            set(&mut data, key, value);
        }
        format.dumps(Some(base), &data)
    }

    #[test]
    fn toml_is_edited_where_it_stands() {
        let provider = json!({"name": "Tachyon", "base_url": "http://127.0.0.1:8787/v1"});
        let changes = [("model", json!("tachyon/a")), ("model_provider", json!("tachyon")), ("model_providers.tachyon", provider)];
        let text = edited(Format::Toml, THEIRS, &changes);
        // The new key stands before the first table, the rest is untouched.
        let expected = THEIRS
            .replace("\"gpt-6.1-sol\"", "\"tachyon/a\"")
            .replace("when = 2026-12-01\n", "when = 2026-12-01\nmodel_provider = \"tachyon\"\n");
        assert!(text.starts_with(&expected), "{text}");
        assert!(text.contains("[model_providers.tachyon]\nname = \"Tachyon\"\nbase_url = \"http://127.0.0.1:8787/v1\"\n"), "{text}");
        assert!(!text.contains("[model_providers]"), "{text}");
        let back = [("model", json!("gpt-6.1-sol")), ("model_provider", absent()), ("model_providers.tachyon", absent())];
        assert_eq!(edited(Format::Toml, &text, &back), THEIRS);
        // Nothing changed: not a byte.
        assert_eq!(edited(Format::Toml, THEIRS, &[]), THEIRS);
        let windows = THEIRS.replace('\n', "\r\n");
        assert_eq!(edited(Format::Toml, &windows, &[]), windows);
        assert!(!edited(Format::Toml, &windows, &changes).replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn toml_values_are_read() {
        let data = Format::Toml.loads(THEIRS).unwrap();
        assert_eq!(get(&data, "mcp_servers.docs"), json!({"url": "https://x", "args": ["a", 1]}));
        assert_eq!(data["projects"], json!({"c:\\a.b": {"trust_level": "trusted"}}));
        assert!(Format::Toml.loads("a = ").is_err());
        assert_eq!(Format::Toml.dumps(None, &Map::from_iter([("a".into(), json!({"b": {"c": 1}}))])), "[a.b]\nc = 1\n");
    }

    #[test]
    fn an_env_file_keeps_its_other_lines() {
        let theirs = "# keys\r\nexport FOO=\"a b\" # x\r\n\r\nHTTPS_PROXY=http://old:1\r\n";
        assert_eq!(Format::Env.loads(theirs).unwrap()["env"], json!({"FOO": "a b", "HTTPS_PROXY": "http://old:1"}));
        let text = edited(Format::Env, theirs, &[("env.HTTPS_PROXY", json!("http://new:1")), ("env.NO_PROXY", json!("localhost,127.0.0.1"))]);
        assert_eq!(text, "# keys\r\nexport FOO=\"a b\" # x\r\n\r\nHTTPS_PROXY=http://new:1\r\nNO_PROXY=localhost,127.0.0.1\r\n");
        assert_eq!(edited(Format::Env, &text, &[("env.HTTPS_PROXY", json!("http://old:1")), ("env.NO_PROXY", absent())]), theirs);
        assert_eq!(edited(Format::Env, "", &[]), "");
        assert!(Format::Env.loads("# nothing\n").unwrap().is_empty());
    }

    #[test]
    fn a_file_says_what_it_is_written_in() {
        assert_eq!(Format::of(Path::new("/x/.codex/config.toml")), Format::Toml);
        assert_eq!(Format::of(Path::new("/x/.codex/.env")), Format::Env);
        assert_eq!(Format::of(Path::new("/x/opencode.jsonc")), Format::Json);
    }
}
