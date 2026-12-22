//! A Responses API request as the Anthropic Messages request the rest of the proxy works on.
//!
//! Codex sends the whole conversation every time (`store: false`), as a flat list of items: its
//! instructions and its rules are developer messages at the start of it. What an item says must
//! come out the same in every request, and the same as the reply it came from: the conversation
//! is recognised by it (sessions/digest.rs).

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Map, Value};

use super::MARK;
use crate::json::str_of;
use crate::prompt::{found_tools, COMPACT, FOREIGN_SUMMARY, SUMMARY_FOLLOWS};

static CWD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<cwd>\s*([^<]+?)\s*</cwd>").expect("valid regex"));

/// What a tool is in the client's request; the model knows it by its flat name.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Original {
    pub namespace: Option<String>,
    pub name: String,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Function,
    /// Its input is a text, not an object.
    Custom,
    /// Codex's search for the tools it does not list (the apps of a ChatGPT login can be
    /// hundreds): a call of it is an item of its own.
    Search,
}

pub(super) type Tools = HashMap<String, Original>;

/// A request turned into a Messages one, and what is needed to answer it as a Responses one.
#[derive(Debug)]
pub(super) struct Asked {
    pub body: Value,
    pub tools: Tools,
    /// The conversation is to be summarized (Codex's compaction for OpenAI's provider): the
    /// answer is one "compaction" item.
    pub compact: bool,
}

/// The type of Codex's tool search, and its name for the model.
pub(super) const SEARCH: &str = "tool_search";
/// The argument a custom tool's text is in, for the model.
pub(super) const CUSTOM_INPUT: &str = "input";

pub(super) fn to_messages(request: &Value) -> Asked {
    let mut conversation = Conversation::default();
    match &request["input"] {
        Value::String(text) => conversation.push("user", text_block(text)),
        Value::Array(items) => items.iter().for_each(|item| conversation.item(item)),
        _ => {}
    }
    let Conversation { mut system, messages, mut extra_tools, found, compact, cwd } = conversation;
    if let Some(instructions) = request["instructions"].as_str().filter(|text| !text.trim().is_empty()) {
        system.insert(0, instructions.to_string());
    }
    if let Some(cwd) = cwd {
        system.push(format!("Working directory: {cwd}")); // read by prompt.rs too
    }
    extra_tools.splice(0..0, request["tools"].as_array().into_iter().flatten().cloned());
    let (tools, mut originals) = tools(&extra_tools);
    let names: Vec<&String> = found.keys().filter(|name| !originals.contains_key(*name)).collect();
    let names = json!(names);
    originals.extend(found);

    let mut body = json!({
        "model": request["model"],
        "stream": request["stream"],
        "system": system.join("\n\n"),
        "messages": messages,
    });
    if !tools.is_empty() {
        body["tools"] = Value::Array(tools);
        body["web_search_in_chat"] = json!(true);
        body["found_tools"] = names;
    }
    if let Some(choice) = tool_choice(request, &originals) {
        body["tool_choice"] = choice;
    }
    if let Some(effort) = request["reasoning"]["effort"].as_str() {
        // Codex's two beyond "max" are "max" with more of Codex around it.
        let effort = if ["ultra", "persistent"].contains(&effort) { "max" } else { effort };
        body["output_config"] = json!({"effort": effort});
    }
    if request["reasoning"]["summary"].as_str().is_some_and(|summary| summary != "none") {
        body["thinking"] = json!({"type": "adaptive"});
    }
    let format = &request["text"]["format"];
    if format["type"] == "json_schema" {
        body["output_format"] = json!({"type": "json_schema", "schema": format["schema"]});
    }
    Asked { body, tools: originals, compact }
}

/// The flat name of a tool in a namespace: "multi_agent_v1" + "spawn_agent".
fn flat_name(namespace: Option<&str>, name: &str) -> String {
    match namespace.map(|ns| ns.trim_end_matches('_')).filter(|ns| !ns.is_empty()) {
        Some(ns) => format!("{ns}__{name}"),
        None => name.to_string(),
    }
}

/// The tools as Messages ones (with an input_schema), and what each is in the request. OpenAI's
/// own ones that run on its servers are left out, but for the web search, which is Tachyon's here.
fn tools(all: &[Value]) -> (Vec<Value>, Tools) {
    let (mut tools, mut originals) = (Vec::new(), Tools::new());
    let mut add = |tool: &Value, namespace: Option<&str>| {
        let (kind, name) = match str_of(&tool["type"]) {
            "function" => (Kind::Function, str_of(&tool["name"])),
            "custom" => (Kind::Custom, str_of(&tool["name"])),
            SEARCH if tool["execution"] == "client" => (Kind::Search, SEARCH),
            _ => return,
        };
        if name.is_empty() {
            return;
        }
        let flat = flat_name(namespace, name);
        if originals.contains_key(&flat) {
            return;
        }
        let description = str_of(&tool["description"]);
        tools.push(match kind {
            Kind::Function | Kind::Search => {
                let schema = Some(&tool["parameters"]).filter(|p| p.is_object()).cloned().unwrap_or_else(|| json!({"type": "object"}));
                json!({"name": flat, "description": description, "input_schema": schema})
            }
            Kind::Custom => custom_tool(&flat, description, &tool["format"]),
        });
        originals.insert(flat, Original { namespace: namespace.map(str::to_string), name: name.into(), kind });
    };
    let mut web = None;
    for tool in all {
        match str_of(&tool["type"]) {
            "namespace" => {
                let namespace = str_of(&tool["name"]);
                tool["tools"].as_array().into_iter().flatten().for_each(|inner| add(inner, Some(namespace)));
            }
            kind if kind.starts_with("web_search") => web = Some(web_search(tool)),
            _ => add(tool, None),
        }
    }
    tools.extend(web);
    (tools, originals)
}

/// A tool whose input is a text ("freeform"): here the text is one argument.
fn custom_tool(name: &str, description: &str, format: &Value) -> Value {
    let mut about = format!(
        "{}\n\nHere it is called like the other tools, with a JSON object: its whole text goes into the argument `{CUSTOM_INPUT}`, as one JSON string.",
        // Codex's own words for the form it is called in elsewhere.
        description.replace("This is a FREEFORM tool, so do not wrap the patch in JSON.", "").trim()
    );
    if let Some(grammar) = format["definition"].as_str().filter(|text| !text.trim().is_empty()) {
        about.push_str(&format!(" The text must follow this {} grammar:\n{}", str_of(&format["syntax"]), grammar.replace("\r\n", "\n").trim()));
    }
    json!({
        "name": name,
        "description": about,
        "input_schema": {"type": "object", "properties": {CUSTOM_INPUT: {"type": "string"}}, "required": [CUSTOM_INPUT]},
    })
}

fn web_search(tool: &Value) -> Value {
    let mut web = json!({"type": "web_search_20250305", "name": "web_search"});
    if let Some(domains) = tool["filters"]["allowed_domains"].as_array().filter(|list| !list.is_empty()) {
        web["allowed_domains"] = json!(domains);
    }
    web
}

fn tool_choice(request: &Value, tools: &Tools) -> Option<Value> {
    let mut choice = match &request["tool_choice"] {
        Value::String(word) if word == "none" => json!({"type": "none"}),
        Value::String(word) if word == "required" => json!({"type": "any"}),
        Value::Object(tool) => {
            let name = flat_name(tool.get("namespace").and_then(Value::as_str), tool.get("name").map(str_of).unwrap_or_default());
            if !tools.contains_key(&name) {
                return None;
            }
            json!({"type": "tool", "name": name})
        }
        _ => json!({"type": "auto"}),
    };
    if request["parallel_tool_calls"] == false {
        choice["disable_parallel_tool_use"] = json!(true);
    } else if choice["type"] == "auto" {
        return None;
    }
    Some(choice)
}

#[derive(Default)]
struct Conversation {
    /// The developer messages before the conversation.
    system: Vec<String>,
    /// Consecutive items of a side are one message, as the reply they came from was.
    messages: Vec<Value>,
    extra_tools: Vec<Value>,
    /// The tools that searches found: told to the model where they were found, not at the start.
    found: Tools,
    compact: bool,
    /// Codex says where it works in its first message, and again when that changes: the first
    /// one counts, or the start of the prompt would change in the middle of a conversation.
    cwd: Option<String>,
}

fn text_block(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

impl Conversation {
    fn push(&mut self, role: &str, block: Value) {
        match self.messages.last_mut() {
            Some(last) if last["role"] == role => last["content"].as_array_mut().expect("made here as a list").push(block),
            _ => self.messages.push(json!({"role": role, "content": [block]})),
        }
    }

    fn call(&mut self, item: &Value, name: &str, input: Value) {
        let id = item["call_id"].as_str().unwrap_or_else(|| str_of(&item["id"]));
        self.push("assistant", json!({"type": "tool_use", "id": id, "name": name, "input": input}));
    }

    fn item(&mut self, item: &Value) {
        let name = || flat_name(item["namespace"].as_str(), str_of(&item["name"]));
        match item["type"].as_str().unwrap_or("message") {
            "message" => self.message(item),
            "function_call" => {
                let arguments = serde_json::from_str::<Value>(str_of(&item["arguments"])).ok().filter(Value::is_object);
                self.call(item, &name(), arguments.unwrap_or_else(|| json!({})));
            }
            "custom_tool_call" => self.call(item, &name(), json!({CUSTOM_INPUT: item["input"]})),
            "local_shell_call" => self.call(item, "local_shell", item["action"].clone()),
            "tool_search_call" => self.call(item, SEARCH, item["arguments"].clone()),
            "function_call_output" | "custom_tool_call_output" => self.result(item, output(&item["output"])),
            "tool_search_output" => {
                let (told, found) = tools(item["tools"].as_array().map(Vec::as_slice).unwrap_or_default());
                self.found.extend(found);
                self.result(item, json!(found_tools(&told)));
            }
            "additional_tools" => self.extra_tools.extend(item["tools"].as_array().into_iter().flatten().cloned()),
            "agent_message" => {
                let text = format!("Message from the agent {} to {}:\n{}", str_of(&item["author"]), str_of(&item["recipient"]), words(&item["content"]));
                self.push("user", text_block(&text));
            }
            "compaction" | "compaction_summary" | "context_compaction" => {
                let text = match summary_of(item) {
                    Some(summary) => format!("{SUMMARY_FOLLOWS}\n\n{summary}"),
                    None => FOREIGN_SUMMARY.to_string(),
                };
                self.push("user", text_block(&text));
            }
            "compaction_trigger" => {
                self.compact = true;
                self.push("user", text_block(COMPACT));
            }
            // The proxy's own searches are not in the reply the chat is recognised by.
            "web_search_call" if !ours(item) => {
                let asked = item["action"]["query"].as_str().unwrap_or_default();
                self.push("assistant", text_block(&format!("[searched the web: {asked}]")));
            }
            "image_generation_call" => self.push("assistant", text_block("[made a picture]")),
            // Thinking is not sent back to a model, and the rest is for OpenAI's servers.
            _ => {}
        }
    }

    fn result(&mut self, item: &Value, content: Value) {
        self.push("user", json!({"type": "tool_result", "tool_use_id": item["call_id"], "content": content}));
    }

    fn message(&mut self, item: &Value) {
        let role = str_of(&item["role"]);
        if role == "developer" || role == "system" {
            let text = words(&item["content"]);
            if self.messages.is_empty() {
                self.system.push(text);
            } else if !text.trim().is_empty() {
                self.push("user", text_block(&format!("<developer_message>\n{text}\n</developer_message>")));
            }
            return;
        }
        let side = if role == "assistant" { "assistant" } else { "user" };
        if self.cwd.is_none() && side == "user" {
            self.cwd = CWD.captures(&words(&item["content"])).map(|c| c[1].to_string());
        }
        match &item["content"] {
            Value::String(text) => self.push(side, text_block(text)),
            Value::Array(parts) => parts.iter().filter_map(part).for_each(|block| self.push(side, block)),
            _ => {}
        }
    }
}

/// The texts of a message's content, one after the other.
fn words(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|part| part["text"].as_str()).collect::<Vec<_>>().join("\n\n"),
        _ => String::new(),
    }
}

/// A part of a message or of a tool's output, as a content block.
fn part(part: &Value) -> Option<Value> {
    match str_of(&part["type"]) {
        "input_text" | "output_text" | "text" => Some(text_block(str_of(&part["text"]))),
        "refusal" => Some(text_block(str_of(&part["refusal"]))),
        "input_image" => Some(image(part)),
        "input_file" => Some(text_block("[file omitted]")),
        "input_audio" => Some(text_block("[audio omitted]")),
        _ => None, // encrypted for OpenAI
    }
}

fn image(part: &Value) -> Value {
    let url = part["image_url"].as_str().or_else(|| part["image_url"]["url"].as_str()).unwrap_or_default();
    if let Some((mime, data)) = url.strip_prefix("data:").and_then(|rest| rest.split_once(";base64,")) {
        return json!({"type": "image", "source": {"type": "base64", "media_type": mime, "data": data}});
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        return json!({"type": "image", "source": {"type": "url", "url": url}});
    }
    text_block("[image omitted: it is only on OpenAI's servers]")
}

/// A tool's output: a text, or a list of parts.
fn output(output: &Value) -> Value {
    match output {
        Value::Array(parts) => Value::Array(parts.iter().filter_map(part).collect()),
        Value::Object(fields) => fields.get("content").cloned().unwrap_or_else(|| output.clone()),
        other => other.clone(),
    }
}

/// The summary in a compaction item the proxy made (None: OpenAI made it, for its models only).
pub(super) fn summary_of(item: &Value) -> Option<&str> {
    item["encrypted_content"].as_str()?.strip_prefix(MARK)?.strip_prefix(':')
}

/// The item is one the proxy made for OpenAI's own kinds (events.rs).
pub(super) fn ours(item: &Value) -> bool {
    str_of(&item["encrypted_content"]).starts_with(MARK) || str_of(&item["id"]).contains(MARK_IN_ID)
}

/// In the ids of the items the proxy makes.
pub(super) const MARK_IN_ID: &str = "_tachyon";

/// What only the proxy could have made is taken out of a conversation that goes on to OpenAI:
/// its thinking and its searches, and its summaries become plain messages (OpenAI refuses one it
/// did not encrypt: a conversation Tachyon summarized goes on there only through the proxy). None: there is nothing of it, the body goes on as it is.
pub(super) fn without_our_items(request: &mut Value) -> bool {
    let Some(items) = request.get_mut("input").and_then(Value::as_array_mut) else { return false };
    if !items.iter().any(ours) {
        return false;
    }
    let old = std::mem::take(items);
    for mut item in old {
        if !ours(&item) {
            items.push(item);
            continue;
        }
        match str_of(&item["type"]) {
            "reasoning" | "web_search_call" => {}
            "compaction" | "compaction_summary" | "context_compaction" => {
                let summary = summary_of(&item).unwrap_or_default();
                let text = format!("{SUMMARY_FOLLOWS}\n\n{summary}");
                items.push(json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]}));
            }
            _ => {
                if let Some(fields) = item.as_object_mut().map(|fields: &mut Map<String, Value>| fields) {
                    fields.shift_remove("id"); // OpenAI does not know it
                }
                items.push(item);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(role: &str, text: &str) -> Value {
        let kind = if role == "assistant" { "output_text" } else { "input_text" };
        json!({"type": "message", "role": role, "content": [{"type": kind, "text": text}]})
    }

    #[test]
    fn a_codex_conversation_becomes_messages() {
        let request = json!({
            "model": "tachyon/claude-opus-5-5", "stream": true, "tool_choice": "auto", "parallel_tool_calls": true,
            "reasoning": {"effort": "xhigh", "summary": "auto"},
            "tools": [
                {"type": "function", "name": "exec_command", "description": "Runs", "parameters": {"type": "object", "properties": {"cmd": {"type": "string"}}}},
                {"type": "custom", "name": "apply_patch", "description": "Edits. This is a FREEFORM tool, so do not wrap the patch in JSON.",
                 "format": {"type": "grammar", "syntax": "lark", "definition": "start: x\r\n"}},
                {"type": "namespace", "name": "mcp__docs__", "tools": [{"type": "function", "name": "read", "parameters": {"type": "object"}}]},
                {"type": "tool_search", "execution": "client", "description": "Finds", "parameters": {"type": "object"}},
                {"type": "image_generation"},
                {"type": "web_search", "external_web_access": false},
            ],
            "input": [
                message("developer", "You are Codex."),
                message("developer", "Rules."),
                message("user", "<environment_context>\n  <cwd>C:\\proj</cwd>\n</environment_context>"),
                message("user", "fix it"),
                {"type": "reasoning", "id": "rs_1", "summary": [], "encrypted_content": "x"},
                message("assistant", "Looking."),
                {"type": "function_call", "name": "exec_command", "arguments": "{\"cmd\": \"ls\"}", "call_id": "c1"},
                {"type": "custom_tool_call", "name": "apply_patch", "input": "*** Begin Patch", "call_id": "c2"},
                {"type": "function_call", "namespace": "mcp__docs__", "name": "read", "arguments": "{}", "call_id": "c3"},
                {"type": "function_call_output", "call_id": "c1", "output": "a.txt"},
                {"type": "custom_tool_call_output", "call_id": "c2", "output": "Done"},
                {"type": "function_call_output", "call_id": "c3", "output": [
                    {"type": "input_text", "text": "see"}, {"type": "input_image", "image_url": "data:image/png;base64,AAAA"}]},
                message("developer", "The mode changed."),
                message("user", "go on"),
            ],
        });
        let asked = to_messages(&request);
        let body = &asked.body;
        assert_eq!(body["system"], "You are Codex.\n\nRules.\n\nWorking directory: C:\\proj");
        let roles: Vec<&str> = body["messages"].as_array().unwrap().iter().map(|m| str_of(&m["role"])).collect();
        assert_eq!(roles, ["user", "assistant", "user"]);
        let reply = &body["messages"][1]["content"];
        assert_eq!(reply[0], json!({"type": "text", "text": "Looking."}));
        assert_eq!(reply[1], json!({"type": "tool_use", "id": "c1", "name": "exec_command", "input": {"cmd": "ls"}}));
        assert_eq!(reply[2]["input"], json!({"input": "*** Begin Patch"}));
        assert_eq!(reply[3]["name"], "mcp__docs__read");
        let results = body["messages"][2]["content"].as_array().unwrap();
        assert_eq!(results[0], json!({"type": "tool_result", "tool_use_id": "c1", "content": "a.txt"}));
        assert_eq!(results[2]["content"][1]["source"], json!({"type": "base64", "media_type": "image/png", "data": "AAAA"}));
        assert_eq!(results[3]["text"], "<developer_message>\nThe mode changed.\n</developer_message>");
        assert_eq!(results[4]["text"], "go on");

        let names: Vec<&str> = body["tools"].as_array().unwrap().iter().map(|t| str_of(&t["name"])).collect();
        assert_eq!(names, ["exec_command", "apply_patch", "mcp__docs__read", "tool_search", "web_search"]);
        let patch = str_of(&body["tools"][1]["description"]);
        assert!(patch.starts_with("Edits.") && patch.contains("lark grammar:\nstart: x") && !patch.contains("FREEFORM"), "{patch}");
        assert_eq!(asked.tools["mcp__docs__read"], Original { namespace: Some("mcp__docs__".into()), name: "read".into(), kind: Kind::Function });
        assert!(asked.tools["apply_patch"].kind == Kind::Custom && !asked.compact);
        assert_eq!(body["output_config"]["effort"], "xhigh");
        assert_eq!(body["thinking"]["type"], "adaptive");
        assert!(body.get("tool_choice").is_none());
    }

    #[test]
    fn found_tools_are_told_where_they_were_found() {
        let search = json!({"type": "tool_search", "execution": "client", "parameters": {"type": "object"}});
        let ask = |input: Value| to_messages(&json!({"tools": [search], "input": input}));
        let before = ask(json!([message("user", "hi")]));
        let calendar = json!({"type": "namespace", "name": "mcp__calendar", "tools": [{"type": "function", "name": "create", "description": "Makes one", "parameters": {"type": "object"}}]});
        let after = ask(json!([
            message("user", "hi"),
            {"type": "tool_search_call", "call_id": "s1", "execution": "client", "arguments": {"query": "calendar"}},
            {"type": "tool_search_output", "call_id": "s1", "execution": "client", "status": "completed", "tools": [calendar]},
            {"type": "function_call", "namespace": "mcp__calendar", "name": "create", "arguments": "{}", "call_id": "c1"},
        ]));
        // The start of the prompt stays: the chat goes on.
        assert_eq!((&before.body["tools"], &before.body["system"]), (&after.body["tools"], &after.body["system"]));
        let messages = &after.body["messages"];
        assert_eq!(messages[1]["content"][0], json!({"type": "tool_use", "id": "s1", "name": "tool_search", "input": {"query": "calendar"}}));
        let told = str_of(&messages[2]["content"][0]["content"]);
        assert!(told.contains("<tool name=\"mcp__calendar__create\">") && told.contains("Makes one"), "{told}");
        assert_eq!(messages[3]["content"][0]["name"], "mcp__calendar__create");
        assert_eq!(after.tools["mcp__calendar__create"].namespace.as_deref(), Some("mcp__calendar"));
        assert_eq!(after.body["found_tools"], json!(["mcp__calendar__create"]));
    }

    #[test]
    fn the_older_form_and_the_plain_one() {
        let asked = to_messages(&json!({"model": "m", "instructions": "Be brief.", "input": "hi", "reasoning": {"effort": "ultra", "summary": "none"}}));
        assert_eq!(asked.body["system"], "Be brief.");
        assert_eq!(asked.body["messages"], json!([{"role": "user", "content": [{"type": "text", "text": "hi"}]}]));
        assert_eq!(asked.body["output_config"]["effort"], "max");
        assert!(asked.body.get("thinking").is_none() && asked.body.get("tools").is_none());
    }

    #[test]
    fn what_must_be_called_is_passed_on() {
        let tool = json!({"type": "function", "name": "f", "parameters": {"type": "object"}});
        let choice = |choice: Value, parallel: bool| to_messages(&json!({"input": "x", "tools": [tool], "tool_choice": choice, "parallel_tool_calls": parallel})).body["tool_choice"].clone();
        assert_eq!(choice(json!("required"), true), json!({"type": "any"}));
        assert_eq!(choice(json!({"type": "function", "name": "f"}), true), json!({"type": "tool", "name": "f"}));
        assert_eq!(choice(json!({"type": "function", "name": "gone"}), true), Value::Null);
        assert_eq!(choice(json!("none"), true), json!({"type": "none"}));
        assert_eq!(choice(json!("auto"), false), json!({"type": "auto", "disable_parallel_tool_use": true}));
    }

    #[test]
    fn compaction_is_asked_for_and_read_again() {
        let asked = to_messages(&json!({"input": [message("user", "hi"), {"type": "compaction_trigger"}]}));
        assert!(asked.compact);
        assert_eq!(asked.body["messages"][0]["content"][1]["text"], COMPACT);

        let ours = json!({"type": "compaction", "encrypted_content": format!("{MARK}:all of it")});
        let text = |item: &Value| str_of(&to_messages(&json!({"input": [item]})).body["messages"][0]["content"][0]["text"]).to_string();
        assert!(text(&ours).ends_with("all of it"));
        assert_eq!(text(&json!({"type": "compaction", "encrypted_content": "gAAAA"})), FOREIGN_SUMMARY);
    }

    #[test]
    fn openai_gets_nothing_only_the_proxy_could_have_made() {
        let theirs = json!({"type": "reasoning", "id": "rs_1", "summary": [], "encrypted_content": "gAAAA"});
        let mut request = json!({"input": [message("user", "hi"), theirs]});
        assert!(!without_our_items(&mut request));
        let mut request = json!({"input": [
            message("user", "hi"),
            theirs,
            {"type": "reasoning", "id": "rs_tachyon1", "summary": [], "encrypted_content": null},
            {"type": "web_search_call", "id": "ws_tachyon1", "action": {"type": "search", "query": "q"}},
            {"type": "message", "id": "msg_tachyon1", "role": "assistant", "content": [{"type": "output_text", "text": "a"}]},
            {"type": "function_call", "id": "fc_tachyon1", "call_id": "c", "name": "f", "arguments": "{}"},
            {"type": "compaction", "id": "cmp_tachyon1", "encrypted_content": format!("{MARK}:short")},
        ]});
        assert!(without_our_items(&mut request));
        let items = request["input"].as_array().unwrap();
        assert_eq!(items.len(), 5);
        assert_eq!(items[1], theirs);
        assert!(items[2].get("id").is_none() && items[3]["call_id"] == "c" && items[3].get("id").is_none());
        assert!(str_of(&items[4]["content"][0]["text"]).ends_with("short"));
    }
}
