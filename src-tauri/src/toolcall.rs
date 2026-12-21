//! Incrementally split model output into text and <tool_call> blocks.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

pub const OPEN: &str = "<tool_call>";
pub const CLOSE: &str = "</tool_call>";

static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^```[a-zA-Z]*\s*|\s*```$").expect("valid regex"));

/// A tool call the model wrote: {"name", "arguments"} parsed into name + input object.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub name: String,
    pub input: Value,
    /// The model left "arguments" out and wrote them next to the name (see beside_the_name).
    pub bare: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Text(String),
    Tool(Call),
    /// A block that tries to be a call (it starts with "{") but can't be parsed: broken JSON,
    /// or cut off at the end of the output (closed = false).
    Bad { raw: String, closed: bool },
}

/// feed() chunks as they stream and get text, tool calls and bad calls back.
///
/// Text that might be the start of "<tool_call>" is held back until it is decided, so callers
/// can forward text to the client immediately.
#[derive(Default)]
pub struct ToolCallParser {
    buffer: String,
    in_call: bool,
    /// In a call: the buffer up to here holds no end of it (see call_end).
    no_end_before: usize,
}

impl ToolCallParser {
    pub fn feed(&mut self, chunk: &str) -> Vec<Item> {
        self.buffer.push_str(chunk);
        let mut out = Vec::new();
        loop {
            if !self.in_call {
                let Some(start) = self.buffer.find(OPEN) else {
                    let keep = partial_prefix_len(&self.buffer, OPEN);
                    let text: String = self.buffer.drain(..self.buffer.len() - keep).collect();
                    if !text.is_empty() {
                        out.push(Item::Text(text));
                    }
                    return out;
                };
                if start > 0 {
                    out.push(Item::Text(self.buffer[..start].to_string()));
                }
                self.buffer.drain(..start + OPEN.len());
                self.in_call = true;
            } else {
                let Some(end) = self.call_end() else { return out };
                out.push(call_or_text(&self.buffer[..end], true));
                self.buffer.drain(..end + CLOSE.len());
                self.in_call = false;
                self.no_end_before = 0;
            }
        }
    }

    /// Where the call in the buffer ends (None: not in what has come so far). At its first
    /// CLOSE, unless its JSON breaks off there and is whole at a later one: that first CLOSE was
    /// inside a string then (the content of a file that mentions the tag).
    fn call_end(&mut self) -> Option<usize> {
        loop {
            let Some(found) = self.buffer[self.no_end_before..].find(CLOSE) else {
                // What was searched is not searched again with the next chunk (a long call comes
                // in many small ones): all but a tail that may be the beginning of a CLOSE.
                let mut searched = self.buffer.len().saturating_sub(CLOSE.len() - 1).max(self.no_end_before);
                while !self.buffer.is_char_boundary(searched) {
                    searched -= 1;
                }
                self.no_end_before = searched;
                return None;
            };
            let end = self.no_end_before + found;
            let block = &self.buffer[..end];
            if !breaks_off(block) {
                let first = self.buffer.find(CLOSE).unwrap_or(end);
                return Some(if parse_call(block).is_some() { end } else { first });
            }
            self.no_end_before = end + CLOSE.len();
        }
    }

    /// Flush at end of stream; an unterminated call is still parsed if its JSON is whole.
    pub fn finish(&mut self) -> Vec<Item> {
        let rest = std::mem::take(&mut self.buffer);
        self.no_end_before = 0;
        if !std::mem::take(&mut self.in_call) {
            return if rest.is_empty() { vec![] } else { vec![Item::Text(rest)] };
        }
        match rest.find(CLOSE) {
            // The JSON broke off at every CLOSE and is not whole now either: the call ended at
            // the first one after all.
            Some(end) if parse_call(&rest).is_none() => {
                let mut items = vec![call_or_text(&rest[..end], true)];
                // What follows is read like any other output: there may be another call in it.
                self.buffer = rest[end + CLOSE.len()..].to_string();
                items.extend(self.feed(""));
                items.extend(self.finish());
                items
            }
            _ => vec![call_or_text(&rest, false)],
        }
    }
}

/// The block is the beginning of a call whose JSON is not whole yet.
fn breaks_off(raw: &str) -> bool {
    let text = without_fences(raw);
    text.starts_with('{')
        && matches!(serde_json::Deserializer::from_str(&text).into_iter::<Value>().next(), Some(Err(e)) if e.is_eof())
}

/// The first JSON value at the start of `text` and its length in bytes; trailing text is fine.
pub fn decode_prefix(text: &str) -> Option<(Value, usize)> {
    let mut values = serde_json::Deserializer::from_str(text).into_iter::<Value>();
    let value = values.next()?.ok()?;
    Some((value, values.byte_offset()))
}

fn without_fences(raw: &str) -> String {
    FENCE.replace_all(raw.trim(), "").into_owned()
}

pub fn parse_call(raw: &str) -> Option<Call> {
    let text = without_fences(raw);
    let start = text.find('{')?;
    let (Value::Object(object), _) = decode_prefix(&text[start..])? else { return None };
    let name = object.get("name")?.as_str()?.to_string();
    let Some(args) = ["arguments", "input", "parameters"].iter().find_map(|k| object.get(*k)) else {
        let input = beside_the_name(object);
        return Some(Call { name, bare: !input.is_empty(), input: Value::Object(input) });
    };
    let input = match args {
        Value::String(s) if s.trim().is_empty() => Value::Object(Map::new()),
        Value::String(s) => serde_json::from_str(s).ok()?,
        other => other.clone(),
    };
    input.is_object().then_some(Call { name, input, bare: false })
}

/// The arguments of a call without "arguments": {"name": "Bash", "command": "ls"} means
/// {"command": "ls"} (seen with Sonnet 5.5, 2026-12-17). Nothing for a tool called without any.
fn beside_the_name(mut object: Map<String, Value>) -> Map<String, Value> {
    object.shift_remove("name");
    // The outside of an API's tool call, not arguments. (A "type" or an "id" may well be one.)
    if object.get("type").and_then(Value::as_str).is_some_and(|t| ["tool_use", "tool_call", "function"].contains(&t)) {
        object.shift_remove("type");
        object.shift_remove("id");
    }
    object
}

fn call_or_text(raw: &str, closed: bool) -> Item {
    if let Some(call) = parse_call(raw) {
        return Item::Tool(call);
    }
    let text = format!("{OPEN}{raw}{}", if closed { CLOSE } else { "" });
    if without_fences(raw).starts_with('{') {
        return Item::Bad { raw: text, closed };
    }
    Item::Text(text) // e.g. prose that mentions the tag
}

/// Emulates the API's stop_sequences on streamed text: feed() returns what can be shown; once a
/// sequence appears, `hit` is set and everything from it on is dropped.
pub struct StopScanner {
    sequences: Vec<String>,
    pub hit: Option<String>,
    buffer: String,
}

impl StopScanner {
    pub fn new(sequences: &[String]) -> Self {
        let sequences = sequences.iter().filter(|s| !s.is_empty()).cloned().collect();
        Self { sequences, hit: None, buffer: String::new() }
    }

    pub fn feed(&mut self, text: &str) -> String {
        if self.hit.is_some() {
            return String::new();
        }
        if self.sequences.is_empty() {
            return text.to_string();
        }
        self.buffer.push_str(text);
        let found = self.sequences.iter().filter_map(|s| Some((self.buffer.find(s.as_str())?, s))).min();
        if let Some((start, sequence)) = found {
            self.hit = Some(sequence.clone());
            let out = self.buffer[..start].to_string();
            self.buffer.clear();
            return out;
        }
        let keep = self.sequences.iter().map(|s| partial_prefix_len(&self.buffer, s)).max().unwrap_or(0);
        self.buffer.drain(..self.buffer.len() - keep).collect()
    }

    pub fn flush(&mut self) -> String {
        std::mem::take(&mut self.buffer)
    }
}

/// Length in bytes of the longest proper prefix of `token` that `text` ends with.
fn partial_prefix_len(text: &str, token: &str) -> usize {
    (1..token.len())
        .rev()
        .find(|&n| token.is_char_boundary(n) && n <= text.len() && text.ends_with(&token[..n]))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
