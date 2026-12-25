//! Flatten an Anthropic Messages request into a single Tachyon user message.
//!
//! Tachyon only accepts one plain-text message per turn and has no custom tool support, so the
//! client's system prompt, tool definitions and full history are rendered as tagged text, and
//! tool use is emulated with <tool_call> blocks that toolcall.rs parses back out.
//!
//! Images/PDFs in the history and files the bridge attached earlier become placeholders here;
//! the server uploads them and swaps in a notice pointing at Tachyon's read_media tool.

mod render;
mod texts;

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::Value;

use crate::attachments::{attach_tool_def, find_markers, Attachment, Source};
use crate::json::str_of;
use crate::toolcall::decode_prefix;
use render::{anthropic_tool, render_system, render_tools, Renderer};
use texts::*;

pub use texts::{
    COMPACT, CONTINUE_AFTER_BRIDGE, DROPPED_AFTER_CALLS, FOREIGN_SUMMARY, INVALID_CALL, NATIVE_CALL_CORRECTION, NATIVE_CALL_FOLLOW_UP,
    READ_MEDIA_AS_TEXT, SUMMARY_FOLLOWS, TOOL_CHOICE_CORRECTION, TRUNCATED_CALL,
};

static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[tachyon-attachment:(\d+)\]\]").expect("valid regex"));
static CWD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?mi)^[ \t-]*(?:Primary working directory|Working directory)\s*:\s*(.+?)\s*$").expect("valid regex")
});

/// A request flattened for Tachyon: the text to send, and what it says about the request.
#[derive(Debug, Clone, Default)]
pub struct Prompt {
    pub rendered: Rendered,
    pub facts: Facts,
}

/// The request as text, and the files it refers to: what a new chat is sent, once.
#[derive(Debug, Clone, Default)]
pub struct Rendered {
    pub text: String,
    /// The bytes of `text` before the conversation: the bridge's rules, the client's system
    /// prompt and its tools. They stay the same through a conversation, and are the same in
    /// every conversation of one client setup.
    pub head_len: usize,
    /// One per placeholder in `text`, in order.
    pub sources: Vec<Source>,
}

/// What the prompt says about the request: read for as long as the turn runs, well after the
/// text has been sent.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// What follows the conversation: the closing instructions, which every later message of
    /// the same chat ends with too (see build_delta).
    pub tail: String,
    pub tool_names: BTreeSet<String>,
    pub web_search: bool,
    /// The web search is one of the tools of a whole conversation (Codex has it in every request),
    /// not what a request is for (Claude Code's WebSearch): the chat is kept for the next turn.
    pub web_in_chat: bool,
    pub cwd: Option<String>,
    /// tool_choice: "*" = any tool, else that tool's name.
    pub required_tool: Option<String>,
    /// output_config.format asks for JSON.
    pub json_output: bool,
    /// Typed tools that were dropped.
    pub unsupported_tools: Vec<String>,
}

/// Tools a client's own search found, as the model is told of them in its result: like the ones
/// the prompt starts with, which stay as they are (the chat goes on).
pub fn found_tools(tools: &[Value]) -> String {
    if tools.is_empty() {
        return "No tool matches.".into();
    }
    let tools: Vec<Cow<'_, Value>> = tools.iter().map(Cow::Borrowed).collect();
    format!("{FOUND_TOOLS}\n<tools>\n{}\n</tools>", render_tools(&tools))
}

/// Like Python's json.dumps(value, ensure_ascii=False): ", " and ": " separators.
pub fn dumps(value: &(impl Serialize + ?Sized)) -> String {
    struct Spaced;
    impl serde_json::ser::Formatter for Spaced {
        fn begin_array_value<W: ?Sized + std::io::Write>(&mut self, writer: &mut W, first: bool) -> std::io::Result<()> {
            if first { Ok(()) } else { writer.write_all(b", ") }
        }
        fn begin_object_key<W: ?Sized + std::io::Write>(&mut self, writer: &mut W, first: bool) -> std::io::Result<()> {
            if first { Ok(()) } else { writer.write_all(b", ") }
        }
        fn begin_object_value<W: ?Sized + std::io::Write>(&mut self, writer: &mut W) -> std::io::Result<()> {
            writer.write_all(b": ")
        }
    }
    let mut out = Vec::new();
    value.serialize(&mut serde_json::Serializer::with_formatter(&mut out, Spaced)).expect("JSON values serialize");
    String::from_utf8(out).expect("JSON is UTF-8")
}

fn compact(value: &Value) -> String {
    serde_json::to_string(value).expect("JSON values serialize")
}

pub fn build_prompt(body: &Value) -> Prompt {
    let all_tools: &[Value] = body["tools"].as_array().map(Vec::as_slice).unwrap_or_default();
    let (mut tools, unsupported) = client_tools(all_tools);
    let web_tool = all_tools.iter().find(|t| is_web_search(t));

    let choice = &body["tool_choice"];
    if choice["type"] == "none" {
        tools.clear();
    } else if !tools.is_empty() {
        tools.push(Cow::Owned(attach_tool_def()));
    }
    let required = required_tool(choice, !tools.is_empty());
    let schema = json_schema(body);

    let system = render_system(&body["system"]);
    let messages: &[Value] = body["messages"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut renderer = Renderer::default();
    let conversation = renderer.messages(messages);

    let mut head: Vec<String> = vec![BRIDGE_INTRO.into()];
    head.extend(builtin_rules(!tools.is_empty(), web_tool, !renderer.sources.is_empty()));
    if !system.is_empty() {
        head.push(format!("<system>\n{system}\n</system>"));
    }
    if !tools.is_empty() {
        head.push(format!("<tools>\n{}\n</tools>", render_tools(&tools)));
        head.push(format!("{TOOL_FORMAT}{}", tool_choice_rule(choice)));
    }
    let head = head.join("\n\n");
    let mut tail: Vec<String> = Vec::new();
    if let Some(schema) = &schema {
        tail.push(JSON_OUTPUT_RULE.replace("{schema}", &compact(schema)));
    }
    let prefilled = messages.last().is_some_and(|m| m["role"] == "assistant");
    tail.push(if prefilled { CONTINUE_TURN } else { NEXT_TURN }.into());
    if !tools.is_empty() {
        tail.push(TOOL_REMINDER.into());
    }
    let tail = tail.join("\n\n");

    let rendered = Rendered {
        text: format!("{head}\n\n<conversation>\n{conversation}\n</conversation>\n\n{tail}"),
        head_len: head.len(),
        sources: renderer.sources,
    };
    let facts = Facts {
        tail,
        // The ones a search found before (responses/request.rs) can be called too.
        tool_names: tools.iter().map(|t| &t["name"]).chain(body["found_tools"].as_array().into_iter().flatten()).map(|name| str_of(name).to_string()).collect(),
        web_search: web_tool.is_some(),
        web_in_chat: web_tool.is_some() && body["web_search_in_chat"] == true,
        cwd: CWD.captures(&system).map(|c| c[1].to_string()),
        required_tool: required,
        json_output: schema.is_some(),
        unsupported_tools: unsupported,
    };
    Prompt { rendered, facts }
}

fn is_web_search(tool: &Value) -> bool {
    str_of(&tool["type"]).starts_with("web_search")
}

/// The client's tools that can be offered as text: those with an input_schema (as the request
/// has them), and the Anthropic-defined ones (see anthropic_tool). Also returns the typed tools
/// that had to be dropped; web_search is not one of them (the model searches with Tachyon's own
/// tool).
fn client_tools(all_tools: &[Value]) -> (Vec<Cow<'_, Value>>, Vec<String>) {
    let (mut tools, mut unsupported) = (Vec::new(), Vec::new());
    for tool in all_tools {
        if tool.get("input_schema").is_some() {
            tools.push(Cow::Borrowed(tool));
        } else if let Some(known) = anthropic_tool(tool) {
            tools.push(Cow::Owned(known));
        } else if !is_web_search(tool) {
            let kind = str_of(&tool["type"]);
            unsupported.push(if kind.is_empty() { str_of(&tool["name"]).to_string() } else { kind.to_string() });
        }
    }
    (tools, unsupported)
}

/// tool_choice as Facts::required_tool.
fn required_tool(choice: &Value, has_tools: bool) -> Option<String> {
    match choice["type"].as_str() {
        _ if !has_tools => None,
        Some("any") => Some("*".to_string()),
        Some("tool") if !str_of(&choice["name"]).is_empty() => Some(str_of(&choice["name"]).to_string()),
        _ => None,
    }
}

/// What the model may use besides the client's tools: read_media for attached files, and its own
/// web search only when the client asked for web_search.
fn builtin_rules(has_tools: bool, web_tool: Option<&Value>, has_attachments: bool) -> Vec<String> {
    if has_tools {
        let builtin_rule = match web_tool {
            Some(web) => format!("{WEB_SEARCH_ALLOWED}{READ_MEDIA_RULE}{}", domain_rule(web)),
            None => format!("{NO_BUILTINS}{READ_MEDIA_RULE}"),
        };
        return vec![BRIDGE_TOOLS.replace("{builtin_rule}", &builtin_rule)];
    }
    let mut rules = Vec::new();
    if let Some(web) = web_tool {
        rules.push(format!("{WEB_SEARCH_TASK}{}", domain_rule(web)));
    }
    if has_attachments {
        rules.push(READ_MEDIA_RULE.into());
    }
    rules
}

/// Replace placeholders with read_media notices (or the reason a file is missing).
///
/// Only the `limit` most recently referenced files are attached; returns them oldest first.
pub fn apply_attachments(
    text: &str,
    results: &[Result<Attachment, String>],
    limit: usize,
) -> (String, Vec<Attachment>) {
    let mut kept: Vec<&Attachment> = Vec::new(); // newest first
    for attachment in results.iter().rev().flatten() {
        if kept.len() < limit && !kept.iter().any(|k| k.file_id == attachment.file_id) {
            kept.push(attachment);
        }
    }
    let text = PLACEHOLDER.replace_all(text, |caps: &regex::Captures| {
        let Some(result) = caps[1].parse::<usize>().ok().and_then(|i| results.get(i)) else {
            return caps[0].to_string();
        };
        match result {
            Err(e) => format!("[file could not be attached: {e}]"),
            Ok(a) if !kept.iter().any(|k| k.file_id == a.file_id) => {
                ATTACHMENT_LIMIT_OMITTED.replace("{limit}", &limit.to_string())
            }
            Ok(a) => a.notice(),
        }
    });
    (text.into_owned(), kept.into_iter().rev().cloned().collect())
}

/// The first of two messages a new chat gets when the head goes ahead on its own (see
/// Rendered::head_len): the head and the note that the conversation follows.
pub fn head_message(head: &str) -> String {
    format!("{head}\n\n{HEAD_ONLY}")
}

/// What a chat that already holds the conversation up to `from` is sent next (session reuse).
#[derive(Debug, Clone, Default)]
pub struct Delta {
    /// The messages from `from` on, rendered like the conversation, and the closing instructions.
    pub text: String,
    /// One per placeholder in `text`, in order.
    pub sources: Vec<Source>,
    /// Files the bridge attached in the reply before `from` (its markers): the chat needs them
    /// too if it does not have them yet.
    pub marked: Vec<Source>,
}

/// The request's messages from `from` on, for the chat that holds the ones before. `tail` is
/// the request's Facts::tail; `dropped`: the chat's last reply went on after its tool calls.
pub fn build_delta(body: &Value, from: usize, tail: &str, dropped: bool) -> Delta {
    let messages: &[Value] = body["messages"].as_array().map(Vec::as_slice).unwrap_or_default();
    let (held, new) = messages.split_at(from.min(messages.len()));
    let mut renderer = Renderer::default();
    renderer.skip(held);
    let conversation = renderer.messages(new);
    let last_reply = held.iter().rev().take_while(|m| m["role"] == "assistant");
    let marked = last_reply
        .flat_map(|m| match &m["content"] {
            Value::String(text) => find_markers(text),
            Value::Array(blocks) => blocks.iter().filter(|b| b["type"] == "text").flat_map(|b| find_markers(str_of(&b["text"]))).collect(),
            _ => Vec::new(),
        })
        .map(|path| Source::path(&path))
        .collect();
    let note = if dropped { format!("{DROPPED_AFTER_CALLS}\n\n") } else { String::new() };
    Delta { text: format!("{note}{conversation}\n\n{tail}"), sources: renderer.sources, marked }
}

/// Last line of the prompt: without it, models buried in a long agent prompt often announce
/// reading the files and then end the turn without calling read_media.
pub fn attachment_hint(attachments: &[Attachment]) -> String {
    let files: Vec<String> = attachments.iter().map(|a| format!("\"{}\" (file_id: {})", a.name, a.file_id)).collect();
    format!(
        "Attached files for this turn: {}. If the request needs them, START your turn by calling \
         the built-in read_media tool on them with real native function calls (not <tool_call> \
         text). Only after you have read them, write your reply.",
        files.join(", ")
    )
}

/// The message that resumes a turn in its chat: the results of the calls the bridge handled
/// itself (if any), then the note saying how to go on.
pub fn continuation(results: &str, note: &str) -> String {
    let results = results.trim();
    let results = if results.is_empty() { String::new() } else { format!("{results}\n\n") };
    format!("{results}{note}\n\n{TOOL_REMINDER}")
}

/// A note from the bridge as a message of its own in the turn's chat.
pub fn follow_up(note: &str) -> String {
    format!("{note}\n\n{TOOL_REMINDER}")
}

/// The JSON value in a reply that was asked to be only JSON (drops fences and chatter); the text
/// unchanged if there is none.
pub fn extract_json(text: &str) -> String {
    let body = text.trim();
    let mut starts: Vec<usize> = [body.find('{'), body.find('[')].into_iter().flatten().collect();
    starts.sort();
    for start in starts {
        if let Some((_, end)) = decode_prefix(&body[start..]) {
            return body[start..start + end].to_string();
        }
    }
    body.to_string()
}

/// The proxy's token count: UTF-8 bytes / 4. Tachyon's capacity is in bytes (see
/// catalog::CAPACITY), so usage reported this way lines up with the windows the clients get.
pub fn estimate_tokens(text: &str) -> usize {
    text.len().div_ceil(4)
}

/// The schema of output_config.format (or the older top-level output_format).
fn json_schema(body: &Value) -> Option<Value> {
    let format = match &body["output_config"]["format"] {
        Value::Null => &body["output_format"],
        format => format,
    };
    (format["type"] == "json_schema" && format["schema"].is_object()).then(|| format["schema"].clone())
}

/// The domain filters of Anthropic's web_search tool, as instructions.
fn domain_rule(web_tool: &Value) -> String {
    let list = |key: &str| -> Option<String> {
        let domains: Vec<&str> = web_tool[key].as_array()?.iter().filter_map(Value::as_str).collect();
        (!domains.is_empty()).then(|| domains.join(", "))
    };
    let mut rules = String::new();
    if let Some(allowed) = list("allowed_domains") {
        rules += &format!(" Only use pages from these domains: {allowed}.");
    }
    if let Some(blocked) = list("blocked_domains") {
        rules += &format!(" Never use pages from these domains: {blocked}.");
    }
    rules
}

fn tool_choice_rule(choice: &Value) -> String {
    let mut rules = Vec::new();
    if choice["type"] == "any" {
        rules.push("- In this turn you MUST call at least one tool.".to_string());
    } else if choice["type"] == "tool" {
        rules.push(format!("- In this turn you MUST call the tool `{}`.", str_of(&choice["name"])));
    }
    if choice["disable_parallel_tool_use"].as_bool().unwrap_or(false) {
        rules.push("- Call at most one tool in this turn.".into());
    }
    if rules.is_empty() { String::new() } else { format!("\n{}", rules.join("\n")) }
}

#[cfg(test)]
mod tests;
