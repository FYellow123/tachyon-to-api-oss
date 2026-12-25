//! The fingerprint of a conversation: what tells that the messages a client sends are the ones a
//! kept Tachyon chat already holds.
//!
//! It is taken over what the messages say, not over how they are written: a client sends the
//! same history a little differently from request to request (a string where there was a list
//! of blocks, cache markers that move, numbers in another notation, thinking it leaves out),
//! and the reply it sends back is the one the bridge gave it only as far as its content goes.

use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::json::str_of;

/// The fingerprint so far; `key` gives it for the messages taken in until then.
#[derive(Clone)]
pub(in crate::server) struct Digest {
    hasher: Sha256,
    /// The role of the messages being taken in (consecutive ones of a role count as one).
    assistant: Option<bool>,
    /// Text not hashed yet: text blocks that follow each other count as one text.
    text: String,
}

impl std::fmt::Debug for Digest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Digest")
    }
}

impl Digest {
    /// What a chat's first message says besides the conversation: the model, and the parts of
    /// the prompt before and after the conversation (system prompt, tools, closing instructions).
    pub(in crate::server) fn new(model: &str, head: &str, tail: &str) -> Self {
        let mut digest = Digest { hasher: Sha256::new(), assistant: None, text: String::new() };
        digest.feed(b'M', model.as_bytes());
        digest.feed(b'H', head.as_bytes());
        digest.feed(b'F', tail.as_bytes());
        digest
    }

    fn feed(&mut self, tag: u8, bytes: &[u8]) {
        self.hasher.update([tag]);
        self.hasher.update((bytes.len() as u64).to_le_bytes());
        self.hasher.update(bytes);
    }

    fn flush_text(&mut self) {
        let text = std::mem::take(&mut self.text);
        let text = text.trim();
        if !text.is_empty() {
            self.feed(b'T', text.as_bytes());
        }
    }

    /// Take in the next message of the conversation.
    pub(in crate::server) fn message(&mut self, message: &Value) {
        let assistant = message["role"] == "assistant";
        if self.assistant != Some(assistant) {
            self.flush_text();
            self.feed(b'R', &[assistant as u8]);
            self.assistant = Some(assistant);
        }
        match &message["content"] {
            Value::String(text) => self.text.push_str(text),
            Value::Array(blocks) => blocks.iter().for_each(|block| self.block(block)),
            _ => {}
        }
    }

    fn block(&mut self, block: &Value) {
        match str_of(&block["type"]) {
            "text" => self.text.push_str(str_of(&block["text"])),
            "thinking" | "redacted_thinking" => {}
            "tool_use" => {
                self.flush_text();
                self.feed(b'U', str_of(&block["name"]).as_bytes());
                self.feed(b'I', canonical(&block["input"]).as_bytes());
            }
            "tool_result" => {
                self.flush_text();
                let failed = block["is_error"].as_bool().unwrap_or(false);
                self.feed(b'S', &[failed as u8]);
                match &block["content"] {
                    Value::String(text) => self.feed(b'T', text.as_bytes()),
                    Value::Array(items) => {
                        for item in items {
                            match item["type"].as_str() {
                                Some("text") => self.feed(b'T', str_of(&item["text"]).as_bytes()),
                                _ => self.feed(b'O', canonical(&without_cache_marker(item)).as_bytes()),
                            }
                        }
                    }
                    Value::Null => {}
                    other => self.feed(b'O', canonical(other).as_bytes()),
                }
                self.feed(b'E', &[]);
            }
            _ => {
                self.flush_text();
                self.feed(b'O', canonical(&without_cache_marker(block)).as_bytes());
            }
        }
    }

    /// The fingerprint of the messages taken in so far.
    pub(in crate::server) fn key(&self) -> String {
        let mut done = self.clone();
        done.flush_text();
        done.hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// cache_control moves from block to block between requests.
fn without_cache_marker(block: &Value) -> Value {
    let mut block = block.clone();
    if let Some(fields) = block.as_object_mut() {
        fields.remove("cache_control");
    }
    block
}

/// JSON in one notation: keys in order, whole numbers without a fraction (a client that parses
/// and writes the bridge's `5000.0` sends `5000`).
fn canonical(value: &Value) -> String {
    fn write(value: &Value, out: &mut String) {
        match value {
            Value::Null => out.push_str("{}"), // a tool call without input: null, or {}
            Value::Number(number) => match number.as_f64() {
                Some(float) if float.fract() == 0.0 && float.abs() < 9.0e15 => out.push_str(&format!("{}", float as i64)),
                _ => out.push_str(&number.to_string()),
            },
            Value::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write(item, out);
                }
                out.push(']');
            }
            Value::Object(fields) => {
                let mut keys: Vec<&String> = fields.keys().collect();
                keys.sort();
                out.push('{');
                for (i, key) in keys.into_iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&Value::String(key.clone()).to_string());
                    out.push(':');
                    write(&fields[key], out);
                }
                out.push('}');
            }
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = String::new();
    write(value, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn key(messages: &[Value]) -> String {
        let mut digest = Digest::new("M", "head", "tail");
        messages.iter().for_each(|m| digest.message(m));
        digest.key()
    }

    #[test]
    fn the_same_conversation_written_differently_has_the_same_fingerprint() {
        let first = [
            json!({"role": "user", "content": [{"type": "text", "text": "hi", "cache_control": {"type": "ephemeral"}}]}),
            json!({"role": "system", "content": [{"type": "text", "text": "# Environment"}]}),
            json!({"role": "assistant", "content": [
                {"type": "thinking", "thinking": "hm", "signature": "s"},
                {"type": "text", "text": "I will run it.  \n"},
                {"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {"command": "ls", "timeout": 5000.0}},
            ]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_1", "content": "a\nb"}]}),
        ];
        let again = [
            json!({"role": "user", "content": "hi"}),
            json!({"role": "system", "content": "# Environment"}),
            json!({"role": "assistant", "content": [{"type": "text", "text": "I will run it."}]}),
            json!({"role": "assistant", "content": [
                {"type": "tool_use", "id": "other", "name": "Bash", "input": {"timeout": 5000, "command": "ls"}},
            ]}),
            json!({"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "other", "content": [{"type": "text", "text": "a\nb"}],
                 "cache_control": {"type": "ephemeral"}},
            ]}),
        ];
        assert_eq!(key(&first), key(&again));
    }

    #[test]
    fn what_was_said_changes_the_fingerprint() {
        let base = [
            json!({"role": "user", "content": "hi"}),
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "t", "name": "Bash", "input": {"command": "ls"}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t", "content": "a"}]}),
        ];
        let mut other_input = base.clone();
        other_input[1]["content"][0]["input"]["command"] = json!("pwd");
        let mut other_result = base.clone();
        other_result[2]["content"][0]["content"] = json!("b");
        let mut failed = base.clone();
        failed[2]["content"][0]["is_error"] = json!(true);
        let mut other_text = base.clone();
        other_text[0]["content"] = json!("hi!");
        let keys: Vec<String> = [&base, &other_input, &other_result, &failed, &other_text].iter().map(|m| key(m.as_slice())).collect();
        for (i, a) in keys.iter().enumerate() {
            for b in &keys[i + 1..] {
                assert_ne!(a, b);
            }
        }
        // Where one message ends and the next starts matters between roles, not within one.
        assert_ne!(
            key(&[json!({"role": "user", "content": "ab"})]),
            key(&[json!({"role": "user", "content": "a"}), json!({"role": "assistant", "content": "b"})])
        );
        let mut other_model = Digest::new("N", "head", "tail");
        base.iter().for_each(|m| other_model.message(m));
        assert_ne!(other_model.key(), keys[0]);
    }

    #[test]
    fn a_fingerprint_can_be_taken_on_the_way() {
        let messages = [
            json!({"role": "user", "content": "one"}),
            json!({"role": "assistant", "content": "two"}),
            json!({"role": "user", "content": "three"}),
        ];
        let mut digest = Digest::new("M", "head", "tail");
        digest.message(&messages[0]);
        digest.message(&messages[1]);
        let midway = digest.key();
        digest.message(&messages[2]);
        assert_eq!(midway, key(&messages[..2]));
        assert_eq!(digest.key(), key(&messages));
    }
}
