//! The clients' JSON/JSONC config files: exact reads and writes, and dotted keys in them.

use std::path::Path;

use serde_json::{json, Map, Value};

use crate::problem::Problem;

/// Marks a key that did not exist (saved values) or is to be deleted (set).
pub(super) fn absent() -> Value {
    json!({"__absent__": true})
}

fn is_absent(value: &Value) -> bool {
    *value == absent()
}

pub(super) fn get(data: &Map<String, Value>, dotted: &str) -> Value {
    let mut parts = dotted.split('.');
    let mut node = data.get(parts.next().unwrap_or_default());
    for part in parts {
        node = node.and_then(Value::as_object).and_then(|object| object.get(part));
    }
    node.cloned().unwrap_or_else(absent)
}

/// Set a dotted key; absent() deletes it and prunes parents that end up empty.
pub(super) fn set(data: &mut Map<String, Value>, dotted: &str, value: &Value) {
    let parts: Vec<&str> = dotted.split('.').collect();
    set_at(data, &parts, value);
}

fn set_at(node: &mut Map<String, Value>, parts: &[&str], value: &Value) {
    let Some((first, rest)) = parts.split_first() else { return };
    if rest.is_empty() {
        if is_absent(value) {
            node.shift_remove(*first);
        } else {
            node.insert(first.to_string(), value.clone());
        }
        return;
    }
    if !node.get(*first).is_some_and(Value::is_object) {
        if is_absent(value) {
            return;
        }
        node.insert(first.to_string(), Value::Object(Map::new()));
    }
    let emptied = {
        let child = node.get_mut(*first).and_then(Value::as_object_mut).expect("an object was just ensured");
        set_at(child, rest, value);
        child.is_empty()
    };
    if is_absent(value) && emptied {
        node.shift_remove(*first);
    }
}

/// Exact file text (no newline translation), or None if missing.
pub(super) fn read(path: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The file is replaced in one step: a client that reads it meanwhile, or the next start after
/// the app was killed, finds it whole.
pub(super) fn write(path: &Path, text: &str) -> std::io::Result<()> {
    crate::atomic::write(path, text.as_bytes())
}

/// indent=2 JSON with a final newline (what Python's json.dumps(indent=2) wrote).
pub(super) fn dumps(data: &Map<String, Value>) -> String {
    serde_json::to_string_pretty(data).expect("JSON serializes") + "\n"
}

pub(super) fn loads(text: &str) -> Result<Map<String, Value>, Problem> {
    let text = strip_jsonc(text.trim_start_matches('\u{feff}'));
    match serde_json::from_str(&text).map_err(Problem::error)? {
        Value::Object(data) => Ok(data),
        _ => Err(Problem::new("json.not_object")),
    }
}

/// Drop // and /* */ comments and trailing commas outside strings.
fn strip_jsonc(text: &str) -> String {
    // Only ASCII bytes are dropped (or whole runs ending at an ASCII byte), so the UTF-8 stays valid.
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut out = Vec::with_capacity(n);
    let (mut i, mut in_string) = (0, false);
    while i < n {
        let ch = bytes[i];
        if in_string {
            out.push(ch);
            if ch == b'\\' && i + 1 < n {
                out.push(bytes[i + 1]);
                i += 2;
                continue;
            }
            in_string = ch != b'"';
            i += 1;
        } else if ch == b'"' {
            in_string = true;
            out.push(ch);
            i += 1;
        } else if bytes[i..].starts_with(b"//") {
            i = bytes[i..].iter().position(|&b| b == b'\n').map_or(n, |end| i + end);
        } else if bytes[i..].starts_with(b"/*") {
            i = find(&bytes[i + 2..], b"*/").map_or(n, |end| i + 2 + end + 2);
        } else if ch == b',' {
            // A trailing comma: what follows it, comments aside, closes the list or the object.
            if bytes.get(skip_blank(bytes, i + 1)).is_some_and(|b| !b"}]".contains(b)) {
                out.push(ch);
            }
            i += 1;
        } else {
            out.push(ch);
            i += 1;
        }
    }
    String::from_utf8(out).expect("only ASCII bytes were dropped")
}

/// The index of the first byte from `i` on that is neither whitespace nor in a comment.
fn skip_blank(bytes: &[u8], mut i: usize) -> usize {
    let n = bytes.len();
    loop {
        if i < n && b" \t\r\n".contains(&bytes[i]) {
            i += 1;
        } else if bytes[i.min(n)..].starts_with(b"//") {
            i = bytes[i..].iter().position(|&b| b == b'\n').map_or(n, |end| i + end);
        } else if bytes[i.min(n)..].starts_with(b"/*") {
            i = find(&bytes[i + 2..], b"*/").map_or(n, |end| i + 2 + end + 2);
        } else {
            return i;
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_jsonc_keeps_strings_intact() {
        let text = r#"{"url": "http://x//y", "s": "a,}", /* c */ "n": [1, 2,], "jp": "日本語"// end
}"#;
        let data: Value = serde_json::from_str(&strip_jsonc(text)).unwrap();
        assert_eq!(data, json!({"url": "http://x//y", "s": "a,}", "n": [1, 2], "jp": "日本語"}));
        // A comment between a trailing comma and the bracket that makes it one.
        let text = "{\"a\": [1, 2, // two\n /* and */ ], \"b\": 1, // last\n}";
        assert_eq!(serde_json::from_str::<Value>(&strip_jsonc(text)).unwrap(), json!({"a": [1, 2], "b": 1}));
        assert_eq!(strip_jsonc("[1, // one\n 2]"), "[1, \n 2]");
    }

    #[test]
    fn dumps_keeps_key_order_like_python() {
        let data = loads(r#"{"z": 1, "a": {"y": [], "b": {}}, "é": "ü"}"#).unwrap();
        assert_eq!(dumps(&data), "{\n  \"z\": 1,\n  \"a\": {\n    \"y\": [],\n    \"b\": {}\n  },\n  \"é\": \"ü\"\n}\n");
    }
}
