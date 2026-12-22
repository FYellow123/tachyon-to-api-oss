//! One client turn while it is translated: the reply blocks so far (`Turn`) and what else the
//! Tachyon events carried (`Seen`).

use serde_json::{json, Value};

use super::blocks::Blocks;
use super::bridge::Bridge;
use super::{plain, Plan};
use crate::attachments::{Attachment, ATTACH_TOOL, MARKER, READ_MEDIA};
use crate::prompt::{dumps, extract_json, INVALID_CALL, TOOL_CHOICE_CORRECTION, TRUNCATED_CALL};
use crate::toolcall::{Call, Item, StopScanner};

/// Continuations within one client turn: after bridge-side tool calls, a broken <tool_call>, or
/// an unmet tool_choice.
pub(super) const MAX_BRIDGE_ROUNDS: usize = 3;
/// Tool calls the bridge answers itself: its attach tool, and read_media mistakenly written as a
/// <tool_call> block (it is Tachyon's native tool; forwarding it would only fail in the client).
const BRIDGE_TOOLS: [&str; 2] = [ATTACH_TOOL, READ_MEDIA];
const WEB_EXPLORE: &str = "web_explore"; // Tachyon's built-in web search (the "web_search" namespace)
/// Tachyon's own compaction: the model summarizes before Tachyon drops the middle of the prompt.
const CONTEXT_CHECKPOINT: &str = "record_context_checkpoint";

/// The state of one client turn while it is translated.
pub(super) struct Turn {
    blocks: Blocks,
    pub(super) stop: StopScanner,
    /// Names of the tool_use blocks sent to the client.
    pub(super) client_calls: Vec<String>,
    /// Reply text held back until the end when it must be JSON.
    held: String,
    json_output: bool,
    /// The text and tool_use blocks the client was given: the reply as it has it.
    given: Vec<Value>,
    /// The model's last message went on after its tool calls; that part was not passed on.
    pub(super) dropped: bool,
    /// The calls whose arguments were next to the name (Call::bare), see written_again.
    bare: Vec<Call>,
    request_id: String,
}

impl Turn {
    pub(super) fn new(plan: &Plan) -> Self {
        Turn {
            blocks: Blocks::new(),
            stop: StopScanner::new(&plan.stop_sequences),
            client_calls: Vec::new(),
            held: String::new(),
            json_output: plan.prompt.json_output,
            given: Vec::new(),
            dropped: false,
            bare: Vec::new(),
            request_id: plan.request_id.clone(),
        }
    }

    /// `call` is one of those calls once more: the model saw its mistake and wrote the same call
    /// again in the right form ("Wait — the format requires …"). The first one is on its way
    /// already; the command must not run twice.
    fn written_again(&mut self, call: &Call) -> bool {
        if self.bare.iter().any(|known| known.name == call.name && known.input == call.input) {
            log::info!("[{}] the same {} call again, now in the right form: skipped", self.request_id, call.name);
            return true;
        }
        if call.bare {
            log::warn!("[{}] {} call without \"arguments\": taking what is next to its name", self.request_id, call.name);
            self.bare.push(call.clone());
        }
        false
    }

    /// The reply the client has, as the message it sends back with its next request (its
    /// thinking aside): what the chat is recognised by then (sessions.rs).
    pub(super) fn reply(&self) -> Value {
        json!({"role": "assistant", "content": self.given})
    }

    /// The model's next message begins (the turn is resumed).
    pub(super) fn resumed(&mut self) -> bool {
        std::mem::take(&mut self.dropped)
    }

    fn give_text(&mut self, value: &str) -> Vec<Value> {
        match self.given.last_mut().and_then(|last| last.get_mut("text")) {
            Some(Value::String(text)) => text.push_str(value), // the last block is a text block
            _ => self.given.push(json!({"type": "text", "text": value})),
        }
        self.blocks.text(value)
    }

    fn show(&mut self, value: &str) -> Vec<Value> {
        if value.is_empty() {
            return Vec::new();
        }
        if self.json_output {
            self.held.push_str(value);
            return Vec::new();
        }
        self.give_text(value)
    }

    pub(super) fn flush_stop(&mut self) -> Vec<Value> {
        let rest = self.stop.flush();
        self.show(&rest)
    }

    /// Events for parsed output; bridge calls are collected in `bridge` (only bad calls depend
    /// on `can_bridge`: without it they are shown as text).
    pub(super) fn handle(&mut self, items: Vec<Item>, bridge: &mut Vec<Bridge>, can_bridge: bool) -> Vec<Value> {
        let mut events = Vec::new();
        for item in items {
            match item {
                Item::Text(value) => {
                    if !self.client_calls.is_empty() || !bridge.is_empty() {
                        self.dropped |= !value.trim().is_empty();
                        continue; // anything after a tool call is the model guessing at results
                    }
                    let shown = self.stop.feed(&value);
                    events.extend(self.show(&shown));
                    if self.stop.hit.is_some() {
                        break;
                    }
                }
                Item::Bad { raw, closed } => {
                    if !self.client_calls.is_empty() {
                        self.dropped = true;
                        continue;
                    }
                    if !can_bridge {
                        if bridge.is_empty() {
                            let shown = self.stop.feed(&raw); // nothing left to try
                            events.extend(self.show(&shown));
                        }
                        continue;
                    }
                    events.extend(self.flush_stop());
                    bridge.push(Bridge::Bad { closed });
                }
                Item::Tool(call) if self.written_again(&call) => self.dropped = true,
                Item::Tool(call) if BRIDGE_TOOLS.contains(&call.name.as_str()) => {
                    events.extend(self.flush_stop());
                    bridge.push(Bridge::Call(call));
                }
                Item::Tool(call) => {
                    events.extend(self.flush_stop());
                    if !self.held.is_empty() {
                        // no JSON answer in a turn that calls tools
                        let held = std::mem::take(&mut self.held);
                        events.extend(self.give_text(&held));
                    }
                    events.extend(self.blocks.tool_use(&call.name, &call.input));
                    self.given.push(json!({"type": "tool_use", "name": call.name, "input": call.input}));
                    self.client_calls.push(call.name);
                }
            }
        }
        events
    }

    /// One of Tachyon's web searches begins, in a conversation that has them among its tools: shown
    /// where it happens. (Claude Code's WebSearch gets them all at the end, with the pages.)
    pub(super) fn searches(&mut self, plan: &Plan, event: &Value) -> Vec<Value> {
        let query = plain(&event["tool_arguments"]["input"]);
        if !plan.prompt.web_in_chat || event["tool_name"] != WEB_EXPLORE || query.is_empty() || !self.client_calls.is_empty() {
            return Vec::new();
        }
        let mut events = self.flush_stop();
        events.extend(self.blocks.web_search(&query, &[]));
        events
    }

    /// Thinking is shown only until the reply's first text or tool call.
    pub(super) fn thinking(&mut self, value: &str) -> Vec<Value> {
        if !self.client_calls.is_empty() || !matches!(self.blocks.open_kind, None | Some("thinking")) {
            return Vec::new();
        }
        self.blocks.thinking(value)
    }

    /// Answer the calls the bridge handled; `results` has one entry per Bridge::Call (see
    /// run_bridge_calls). Returns the events to send (a marker line per attached file), the
    /// files attached, and the calls' results as the model is told them.
    pub(super) fn answer_bridge(
        &mut self,
        bridge: &[Bridge],
        results: Vec<(String, Result<Attachment, String>)>,
        request_id: &str,
    ) -> (Vec<Value>, Vec<Attachment>, String) {
        let (mut events, mut attached, mut told) = (Vec::new(), Vec::new(), String::new());
        let mut results = results.into_iter();
        for item in bridge {
            match item {
                Bridge::Bad { closed } => {
                    let what = if *closed { "unparseable" } else { "cut-off" };
                    log::warn!("[{request_id}] {what} <tool_call> block; asking the model to write it again");
                    let error = if *closed { INVALID_CALL } else { TRUNCATED_CALL };
                    told.push_str(&format!("<tool_result status=\"error\">\n{error}\n</tool_result>\n"));
                }
                Bridge::Call(call) => {
                    let (label, result) = results.next().expect("one result per bridge call");
                    match result {
                        Ok(attachment) => {
                            events.extend(self.give_text(&format!("\n\n{MARKER}{label}\n\n")));
                            told.push_str(&format!(
                                "<tool_result name=\"{}\">\n{}\n</tool_result>\n",
                                call.name,
                                attachment.notice()
                            ));
                            attached.push(attachment);
                        }
                        Err(error) => told.push_str(&format!(
                            "<tool_result name=\"{}\" status=\"error\">\n{label}: {error}\n</tool_result>\n",
                            call.name
                        )),
                    }
                }
            }
        }
        (events, attached, told)
    }

    /// tool_choice any/tool: the real API guarantees the call, so when the model made none, a
    /// note asking for it (once per turn, `asked` = already done).
    pub(super) fn tool_choice_note(&self, plan: &Plan, asked: bool, rounds: usize) -> Option<String> {
        let required = plan.prompt.required_tool.as_ref()?;
        if !self.client_calls.is_empty() || asked || rounds >= MAX_BRIDGE_ROUNDS {
            return None;
        }
        let what = if required == "*" { "one of the tools under <tools>".to_string() } else { format!("the tool `{required}`") };
        log::warn!("[{}] tool_choice requires {what} but no tool was called; asking the model for it", plan.request_id);
        Some(TOOL_CHOICE_CORRECTION.replace("{what}", &what))
    }

    /// The last content events: the JSON answer held back, the web search blocks, an empty text
    /// block when there is no block at all, and closing the open one.
    pub(super) fn finish_blocks(&mut self, plan: &Plan, seen: &Seen) -> Vec<Value> {
        let mut events = Vec::new();
        if !self.held.is_empty() {
            let answer = extract_json(&self.held);
            events.extend(self.give_text(&answer));
        }
        if plan.prompt.web_search && !plan.prompt.web_in_chat && (!seen.web_queries.is_empty() || !seen.web_pages.is_empty()) {
            log::info!(
                "[{}] web search: {} call(s), {} source(s)",
                plan.request_id,
                seen.web_queries.len(),
                seen.web_pages.len()
            );
            events.extend(self.blocks.web_search(&seen.web_queries.join("; "), &seen.web_pages));
        }
        if self.blocks.index == -1 {
            events.extend(self.blocks.open("text", json!({"type": "text", "text": ""})));
        }
        events.extend(self.blocks.close());
        events
    }

    pub(super) fn stop_reason(&self) -> &'static str {
        if !self.client_calls.is_empty() {
            "tool_use"
        } else if self.stop.hit.is_some() {
            "stop_sequence"
        } else {
            "end_turn"
        }
    }
}

/// What the Tachyon events of a turn carried besides the reply blocks.
#[derive(Default)]
pub(super) struct Seen {
    /// All output and thinking text, for the token count, the log and the dump.
    pub(super) output: String,
    pub(super) thinking: String,
    /// WEB_EXPLORE inputs and the pages they used, for web_search.
    web_queries: Vec<String>,
    pub(super) web_pages: Vec<Value>,
}

impl Seen {
    /// A call to one of Tachyon's own tools: logged, and a web search's query kept.
    pub(super) fn builtin_call(&mut self, plan: &Plan, event: &Value) {
        let (name, args) = (plain(&event["tool_name"]), &event["tool_arguments"]);
        let shown = match args {
            Value::Null => String::new(),
            Value::Object(map) if map.is_empty() => String::new(),
            args => format!(" {}", dumps(args).chars().take(200).collect::<String>()),
        };
        log::info!("[{}] Tachyon built-in tool call: {name}{shown}", plan.request_id);
        if name == CONTEXT_CHECKPOINT {
            log::warn!(
                "[{}] Tachyon is compacting this prompt ({} bytes) for {}: its capacity in catalog/models.json may be too high",
                plan.request_id,
                plan.prompt_bytes,
                plan.model
            );
        }
        let input = plain(&args["input"]);
        if name == WEB_EXPLORE && !input.is_empty() {
            self.web_queries.push(input);
        }
    }

    /// A WEB_REFERENCES event: the pages the web search used.
    pub(super) fn add_pages(&mut self, event: &Value) {
        for page in event["references"].as_array().into_iter().flatten() {
            if !self.web_pages.iter().any(|p| p["url"] == page["url"]) {
                self.web_pages.push(page.clone());
            }
        }
    }
}
