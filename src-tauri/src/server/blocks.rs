//! Anthropic content blocks as stream events: which block is open, and the events that open,
//! fill and close text, thinking, tool_use and web search blocks.

use serde_json::{json, Value};

use super::new_id;
use crate::prompt::dumps;

/// What the proxy signs its thinking blocks with (onward.rs knows them by it).
pub(super) const THINKING_SIGNATURE: &str = "tachyon-proxy";

/// Tracks the open content block and builds Anthropic block events.
pub(super) struct Blocks {
    pub(super) index: i64,
    pub(super) open_kind: Option<&'static str>,
    pending_space: String,
}

fn delta(index: i64, delta: Value) -> Value {
    json!({"type": "content_block_delta", "index": index, "delta": delta})
}

impl Blocks {
    pub(super) fn new() -> Self {
        Self { index: -1, open_kind: None, pending_space: String::new() }
    }

    pub(super) fn close(&mut self) -> Vec<Value> {
        let mut events = Vec::new();
        if self.open_kind == Some("thinking") {
            events.push(delta(self.index, json!({"type": "signature_delta", "signature": THINKING_SIGNATURE})));
        }
        if self.open_kind.take().is_some() {
            events.push(json!({"type": "content_block_stop", "index": self.index}));
        }
        events
    }

    pub(super) fn open(&mut self, kind: &'static str, block: Value) -> Vec<Value> {
        let mut events = self.close();
        self.index += 1;
        self.open_kind = Some(kind);
        events.push(json!({"type": "content_block_start", "index": self.index, "content_block": block}));
        events
    }

    pub(super) fn text(&mut self, value: &str) -> Vec<Value> {
        let mut events = Vec::new();
        let mut value = value.to_string();
        if self.open_kind != Some("text") {
            if value.trim().is_empty() {
                self.pending_space.push_str(&value); // no block for whitespace before a tool call
                return events;
            }
            events.extend(self.open("text", json!({"type": "text", "text": ""})));
            value = std::mem::take(&mut self.pending_space) + &value;
        }
        events.push(delta(self.index, json!({"type": "text_delta", "text": value})));
        events
    }

    pub(super) fn thinking(&mut self, value: &str) -> Vec<Value> {
        let mut events = Vec::new();
        if self.open_kind != Some("thinking") {
            events.extend(self.open("thinking", json!({"type": "thinking", "thinking": "", "signature": ""})));
        }
        events.push(delta(self.index, json!({"type": "thinking_delta", "thinking": value})));
        events
    }

    pub(super) fn tool_use(&mut self, name: &str, arguments: &Value) -> Vec<Value> {
        self.pending_space.clear();
        let block = json!({"type": "tool_use", "id": format!("toolu_{}", &new_id()[..24]), "name": name, "input": {}});
        let mut events = self.open("tool_use", block);
        events.push(delta(self.index, json!({"type": "input_json_delta", "partial_json": dumps(arguments)})));
        events.extend(self.close());
        events
    }

    /// The server_tool_use + web_search_tool_result pair the real API returns for its web search
    /// tool; clients (e.g. Claude Code's WebSearch) take the source links from it.
    pub(super) fn web_search(&mut self, query: &str, pages: &[Value]) -> Vec<Value> {
        self.pending_space.clear();
        let tool_id = format!("srvtoolu_{}", &new_id()[..24]);
        let mut events =
            self.open("server_tool_use", json!({"type": "server_tool_use", "id": tool_id, "name": "web_search", "input": {}}));
        events.push(delta(self.index, json!({"type": "input_json_delta", "partial_json": dumps(&json!({"query": query}))})));
        let results: Vec<Value> = pages
            .iter()
            .map(|p| json!({"type": "web_search_result", "url": p["url"], "title": p["title"],
                            "encrypted_content": "", "page_age": null}))
            .collect();
        events.extend(self.open(
            "web_search_tool_result",
            json!({"type": "web_search_tool_result", "tool_use_id": tool_id, "content": results}),
        ));
        events.extend(self.close());
        events
    }
}
