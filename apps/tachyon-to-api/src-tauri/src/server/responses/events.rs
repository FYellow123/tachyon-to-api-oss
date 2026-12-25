//! The proxy's Anthropic events as Responses API events. Codex reads the items from
//! `response.output_item.done` and the text and thinking as it comes from their deltas; the
//! whole output is in `response.completed` too, for a client that did not ask for a stream.

use futures_util::StreamExt;
use serde_json::{json, Value};

use super::request::{Kind, Original, Tools, CUSTOM_INPUT, MARK_IN_ID, SEARCH};
use super::MARK;
use crate::json::str_of;
use crate::prompt::dumps;
use crate::server::new_id;
use crate::tachyon::{EventStream, TachyonError};

/// `events` (translate.rs) for a request with these `tools`; `compact`: the reply is a summary
/// of the conversation, given as one compaction item.
pub(super) fn respond(mut events: EventStream, tools: Tools, compact: bool) -> EventStream {
    Box::pin(async_stream::stream! {
        let mut reply = Reply { tools, compact, ..Reply::default() };
        while let Some(event) = events.next().await {
            match event {
                Ok(event) => {
                    let given = match reply.take(&event) {
                        Ok(given) => given,
                        Err(e) => {
                            yield Err(e);
                            return;
                        }
                    };
                    for event in given {
                        yield Ok(event);
                    }
                }
                Err(e) => {
                    yield Err(e);
                    return;
                }
            }
        }
    })
}

/// The block that is open.
#[derive(Default)]
struct Open {
    kind: String,
    id: String,
    /// The text, the thinking, or a tool call's arguments so far.
    text: String,
    name: String,
    call_id: String,
}

#[derive(Default)]
struct Reply {
    tools: Tools,
    compact: bool,
    id: String,
    model: Value,
    input_tokens: u64,
    output_tokens: u64,
    output: Vec<Value>,
    open: Open,
    /// The summary, while the conversation is compacted.
    summary: String,
}

fn item_id(kind: &str) -> String {
    format!("{kind}{MARK_IN_ID}{}", new_id())
}

impl Reply {
    fn response(&self, status: &str) -> Value {
        json!({
            "id": self.id,
            "object": "response",
            "created_at": chrono::Utc::now().timestamp(),
            "status": status,
            "model": self.model,
            "output": self.output,
        })
    }

    /// An event about the open item.
    fn about(&self, kind: &str, fields: Value) -> Value {
        let mut event = json!({"type": kind, "item_id": self.open.id, "output_index": self.output.len()});
        event.as_object_mut().expect("an object").extend(fields.as_object().cloned().unwrap_or_default());
        event
    }

    fn added(&self, item: Value) -> Value {
        json!({"type": "response.output_item.added", "output_index": self.output.len(), "item": item})
    }

    fn done(&mut self, item: Value) -> Value {
        let event = json!({"type": "response.output_item.done", "output_index": self.output.len(), "item": item});
        self.output.push(item);
        event
    }

    fn take(&mut self, event: &Value) -> Result<Vec<Value>, TachyonError> {
        Ok(match str_of(&event["type"]) {
            "message_start" => {
                self.id = format!("resp{MARK_IN_ID}{}", new_id());
                self.model = event["message"]["model"].clone();
                self.input_tokens = event["message"]["usage"]["input_tokens"].as_u64().unwrap_or_default();
                let response = self.response("in_progress");
                vec![json!({"type": "response.created", "response": response}), json!({"type": "response.in_progress", "response": response})]
            }
            "content_block_start" => self.start(&event["content_block"]),
            "content_block_delta" => self.delta(&event["delta"]),
            "content_block_stop" => self.stop(),
            "message_delta" => {
                self.output_tokens = event["usage"]["output_tokens"].as_u64().unwrap_or_default();
                Vec::new()
            }
            "message_stop" => self.finish()?,
            _ => Vec::new(),
        })
    }

    fn start(&mut self, block: &Value) -> Vec<Value> {
        self.open = Open { kind: str_of(&block["type"]).into(), ..Open::default() };
        if self.compact {
            return Vec::new();
        }
        match self.open.kind.as_str() {
            "text" => {
                self.open.id = item_id("msg");
                let part = json!({"type": "output_text", "text": "", "annotations": []});
                vec![
                    self.added(json!({"type": "message", "id": self.open.id, "status": "in_progress", "role": "assistant", "content": []})),
                    self.about("response.content_part.added", json!({"content_index": 0, "part": part})),
                ]
            }
            "thinking" => {
                self.open.id = item_id("rs");
                let part = json!({"type": "summary_text", "text": ""});
                vec![
                    self.added(json!({"type": "reasoning", "id": self.open.id, "summary": []})),
                    self.about("response.reasoning_summary_part.added", json!({"summary_index": 0, "part": part})),
                ]
            }
            "tool_use" => {
                self.open.name = str_of(&block["name"]).into();
                self.open.call_id = str_of(&block["id"]).replace("toolu_", "call_");
                self.open.id = item_id(match self.original().kind {
                    Kind::Function => "fc",
                    Kind::Custom => "ctc",
                    Kind::Search => "tsc",
                });
                vec![self.added(self.call("in_progress", None))]
            }
            "server_tool_use" => {
                self.open.id = item_id("ws");
                vec![self.added(json!({"type": "web_search_call", "id": self.open.id, "status": "in_progress"}))]
            }
            _ => Vec::new(), // the pages of a search: the answer names them
        }
    }

    fn delta(&mut self, delta: &Value) -> Vec<Value> {
        let (kind, more) = match str_of(&delta["type"]) {
            "text_delta" => ("response.output_text.delta", str_of(&delta["text"])),
            "thinking_delta" => ("response.reasoning_summary_text.delta", str_of(&delta["thinking"])),
            "input_json_delta" => {
                self.open.text.push_str(str_of(&delta["partial_json"])); // sent whole, see stop
                return Vec::new();
            }
            _ => return Vec::new(),
        };
        self.open.text.push_str(more);
        if self.compact || more.is_empty() {
            return Vec::new();
        }
        let index = if kind.contains("reasoning") { "summary_index" } else { "content_index" };
        vec![self.about(kind, json!({index: 0, "delta": more}))]
    }

    /// What the called tool is in the request; one it does not have goes by the name the model used.
    fn original(&self) -> Original {
        let name = &self.open.name;
        self.tools.get(name).cloned().unwrap_or_else(|| Original { namespace: None, name: name.clone(), kind: Kind::Function })
    }

    /// The tool call as an item; `input`: None while it has not come yet.
    fn call(&self, status: &str, input: Option<&str>) -> Value {
        let Original { namespace, name, kind } = self.original();
        let (kind, field) = match kind {
            Kind::Function => ("function_call", "arguments"),
            Kind::Custom => ("custom_tool_call", "input"),
            Kind::Search => {
                let arguments: Value = input.and_then(|input| serde_json::from_str(input).ok()).unwrap_or_else(|| json!({}));
                let kind = format!("{SEARCH}_call");
                return json!({"type": kind, "id": self.open.id, "status": status, "call_id": self.open.call_id, "execution": "client", "arguments": arguments});
            }
        };
        let mut item = json!({"type": kind, "id": self.open.id, "status": status, "call_id": self.open.call_id, "name": name});
        item[field] = json!(input.unwrap_or_default());
        if let Some(namespace) = namespace {
            item["namespace"] = json!(namespace);
        }
        item
    }

    fn stop(&mut self) -> Vec<Value> {
        let text = std::mem::take(&mut self.open.text);
        if self.compact {
            if self.open.kind == "text" {
                self.summary.push_str(&text);
            }
            return Vec::new();
        }
        match self.open.kind.as_str() {
            "text" => {
                let part = json!({"type": "output_text", "text": text, "annotations": []});
                let events = [
                    self.about("response.output_text.done", json!({"content_index": 0, "text": text})),
                    self.about("response.content_part.done", json!({"content_index": 0, "part": part})),
                ];
                let id = self.open.id.clone();
                let done = self.done(json!({"type": "message", "id": id, "status": "completed", "role": "assistant", "content": [part]}));
                events.into_iter().chain([done]).collect()
            }
            "thinking" => {
                let part = json!({"type": "summary_text", "text": text});
                let events = [
                    self.about("response.reasoning_summary_text.done", json!({"summary_index": 0, "text": text})),
                    self.about("response.reasoning_summary_part.done", json!({"summary_index": 0, "part": part})),
                ];
                let id = self.open.id.clone();
                // Nothing where OpenAI's own thinking is encrypted: OpenAI refuses what it did not
                // encrypt, and the conversation may go on there without the proxy (routing off).
                let done = self.done(json!({"type": "reasoning", "id": id, "summary": [part], "encrypted_content": null}));
                events.into_iter().chain([done]).collect()
            }
            "tool_use" => {
                let kind = self.original().kind;
                if kind == Kind::Search {
                    return vec![self.done(self.call("completed", Some(&text)))];
                }
                let custom = kind == Kind::Custom;
                let input = if custom { custom_input(&text) } else { text };
                let what = if custom { "custom_tool_call_input" } else { "function_call_arguments" };
                let field = if custom { "input" } else { "arguments" };
                let events = [
                    self.about(&format!("response.{what}.delta"), json!({"call_id": self.open.call_id, "delta": input})),
                    self.about(&format!("response.{what}.done"), json!({field: input})),
                ];
                let done = self.done(self.call("completed", Some(&input)));
                events.into_iter().chain([done]).collect()
            }
            "server_tool_use" => {
                let query = serde_json::from_str::<Value>(&text).map(|input| input["query"].clone()).unwrap_or_default();
                let id = self.open.id.clone();
                vec![self.done(json!({"type": "web_search_call", "id": id, "status": "completed", "action": {"type": "search", "query": query}}))]
            }
            _ => Vec::new(),
        }
    }

    fn finish(&mut self) -> Result<Vec<Value>, TachyonError> {
        let mut events = Vec::new();
        if self.compact {
            let summary = std::mem::take(&mut self.summary);
            if summary.trim().is_empty() {
                return Err(TachyonError::new(502, "the model wrote no summary of the conversation"));
            }
            let item = json!({"type": "compaction", "id": item_id("cmp"), "encrypted_content": format!("{MARK}:{}", summary.trim())});
            events.push(self.added(item.clone()));
            events.push(self.done(item));
        }
        let mut response = self.response("completed");
        response["usage"] = json!({
            "input_tokens": self.input_tokens,
            "input_tokens_details": {"cached_tokens": 0},
            "output_tokens": self.output_tokens,
            "output_tokens_details": {"reasoning_tokens": 0},
            "total_tokens": self.input_tokens + self.output_tokens,
        });
        events.push(json!({"type": "response.completed", "response": response}));
        Ok(events)
    }
}

/// The text for a custom tool from the arguments the model wrote: the one argument it was told,
/// else the only text there is.
fn custom_input(arguments: &str) -> String {
    let arguments: Value = serde_json::from_str(arguments).unwrap_or_default();
    if let Some(text) = arguments[CUSTOM_INPUT].as_str() {
        return text.to_string();
    }
    let texts: Vec<&str> = arguments.as_object().into_iter().flat_map(|fields| fields.values()).filter_map(Value::as_str).collect();
    match texts.as_slice() {
        [text] => text.to_string(),
        _ => dumps(&arguments),
    }
}

/// The whole response, of a reply that is not streamed.
pub(in crate::server) async fn collect(mut events: EventStream) -> Result<Value, TachyonError> {
    let mut whole = Value::Null;
    while let Some(event) = events.next().await {
        let mut event = event?;
        if event["type"] == "response.completed" {
            whole = event["response"].take();
        }
    }
    Ok(whole)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::server::test_support::{outputs, plan, upstream};
    use crate::server::translate::translate;
    use crate::testing::output;

    fn tools() -> Tools {
        let tool = |namespace: Option<&str>, name: &str, kind| Original { namespace: namespace.map(String::from), name: name.into(), kind };
        Tools::from([
            ("exec".into(), tool(None, "exec", Kind::Function)),
            ("apply_patch".into(), tool(None, "apply_patch", Kind::Custom)),
            ("docs__read".into(), tool(Some("docs"), "read", Kind::Function)),
            (SEARCH.into(), tool(None, SEARCH, Kind::Search)),
        ])
    }

    async fn all(events: EventStream, compact: bool) -> Vec<Value> {
        respond(events, tools(), compact).map(Result::unwrap).collect().await
    }

    fn items(events: &[Value]) -> Vec<Value> {
        events.iter().filter(|e| e["type"] == "response.output_item.done").map(|e| e["item"].clone()).collect()
    }

    #[tokio::test]
    async fn text_and_calls_of_every_kind() {
        let reply = outputs(&[
            "Look", "ing.\n<tool_call>\n{\"name\": \"exec\", \"arguments\": {\"cmd\": \"ls\"}}\n</tool_call>\n",
            "<tool_call>{\"name\": \"apply_patch\", \"arguments\": {\"input\": \"*** Begin\\n+é\"}}</tool_call>",
            "<tool_call>{\"name\": \"docs__read\", \"arguments\": {}}</tool_call>",
        ]);
        let events = all(translate(reply, Arc::new(plan()), None), false).await;
        assert_eq!(events[0]["type"], "response.created");
        let text: String = events.iter().filter(|e| e["type"] == "response.output_text.delta").map(|e| str_of(&e["delta"])).collect();
        let items = items(&events);
        assert_eq!(items.len(), 4);
        assert_eq!(items[0]["content"][0]["text"], text);
        assert!(text.starts_with("Looking."));
        assert_eq!((str_of(&items[1]["type"]), str_of(&items[1]["arguments"])), ("function_call", "{\"cmd\": \"ls\"}"));
        assert_eq!((str_of(&items[2]["type"]), str_of(&items[2]["input"])), ("custom_tool_call", "*** Begin\n+é"));
        assert_eq!((str_of(&items[3]["namespace"]), str_of(&items[3]["name"])), ("docs", "read"));
        assert!(str_of(&items[1]["call_id"]).starts_with("call_"));
        let last = events.last().unwrap();
        assert_eq!(last["type"], "response.completed");
        assert_eq!(last["response"]["output"].as_array().unwrap(), &items);
        assert_eq!(last["response"]["usage"]["input_tokens"], 10);
        // Every item is announced under the index it ends with.
        for (i, item) in items.iter().enumerate() {
            let added = events.iter().find(|e| e["type"] == "response.output_item.added" && e["item"]["id"] == item["id"]).unwrap();
            assert_eq!(added["output_index"], i);
        }
    }

    #[tokio::test]
    async fn a_tool_search_is_an_item_of_its_own() {
        let events = all(translate(outputs(&["<tool_call>{\"name\": \"tool_search\", \"arguments\": {\"query\": \"mail\"}}</tool_call>"]), Arc::new(plan()), None), false).await;
        let item = &items(&events)[0];
        assert_eq!((str_of(&item["type"]), str_of(&item["execution"])), ("tool_search_call", "client"));
        assert_eq!(item["arguments"], json!({"query": "mail"}));
        assert!(str_of(&item["call_id"]).starts_with("call_"));
    }

    #[tokio::test]
    async fn thinking_is_a_reasoning_summary() {
        let mut plan = plan();
        plan.show_thinking = true;
        let events = vec![json!({"event_type": "thinking", "content": "hm"}), output("Yes")];
        let events = all(translate(upstream(events), Arc::new(plan), None), false).await;
        let items = items(&events);
        assert_eq!(items[0]["type"], "reasoning");
        assert_eq!((str_of(&items[0]["summary"][0]["text"]), &items[0]["encrypted_content"]), ("hm", &Value::Null));
        assert!(super::super::request::ours(&items[0]));
        assert!(events.iter().any(|e| e["type"] == "response.reasoning_summary_text.delta" && e["summary_index"] == 0));
        assert_eq!(items[1]["content"][0]["text"], "Yes");
    }

    #[tokio::test]
    async fn a_compaction_is_one_item() {
        let events = all(translate(outputs(&["All ", "of it"]), Arc::new(plan()), None), true).await;
        assert_eq!(items(&events).len(), 1);
        assert_eq!(super::super::request::summary_of(&items(&events)[0]), Some("All of it"));
        let mut empty = respond(translate(outputs(&[" "]), Arc::new(plan()), None), tools(), true);
        let mut failed = false;
        while let Some(event) = empty.next().await {
            failed |= event.is_err();
        }
        assert!(failed);
    }

    #[test]
    fn a_custom_tools_text_is_found() {
        assert_eq!(custom_input(r#"{"input": "a"}"#), "a");
        assert_eq!(custom_input(r#"{"patch": "a"}"#), "a");
        assert_eq!(custom_input(r#"{"a": 1}"#), r#"{"a": 1}"#);
    }

    #[tokio::test]
    async fn a_reply_that_is_not_streamed_is_the_completed_response() {
        let whole = collect(respond(translate(outputs(&["Hi"]), Arc::new(plan()), None), tools(), false)).await.unwrap();
        assert_eq!((str_of(&whole["status"]), str_of(&whole["output"][0]["content"][0]["text"])), ("completed", "Hi"));
    }
}
