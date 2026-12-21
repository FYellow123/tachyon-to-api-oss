//! A chat turn: the message goes out with POST message-requests and its events come back over
//! Azure Web PubSub, the way the web app chats in your_workspace (/api/chats, the SSE route, answers 404
//! there since 2026-11-05); and the reply as Tachyon stored it.

mod listener;
mod socket;

use std::time::Duration;

use futures_util::Stream;
use reqwest::Method;
use serde_json::{json, Value};
use tokio::time::Instant;
use tokio_tungstenite::WebSocketStream;

use super::{EventStream, TachyonClient, TachyonError, WebPage};
use crate::json::str_of;
use listener::{message_events, Listener};

const FINISHED: &str = "FINISHED";
const FAILED: &str = "FAILED";

type Socket = WebSocketStream<reqwest::Upgraded>;

/// The body of POST message-requests: one message for a chat, without attachments.
pub fn message_body(text: String, model: &str, effort: Option<&str>, namespaces: &[String]) -> Value {
    let mut body = json!({
        "userMessage": text,
        "attachedItems": [],
        "modelName": model,
        "toolNamespaces": namespaces,
    });
    if let Some(effort) = effort {
        body["reasoningEffort"] = json!(effort);
    }
    body
}

impl TachyonClient {
    /// The reply of a session's last message as Tachyon stored it: (output text, web pages the
    /// built-in web search used), or None if it can't be fetched. The events never carry the
    /// pages, and they drop the output after "< " when no ">" follows; the stored copy is whole.
    pub async fn stored_reply(&self, session_id: &str) -> Option<(String, Vec<WebPage>)> {
        let data = match self.messages(session_id).await {
            Ok(data) => data,
            Err(e) => {
                // A safety net: the streamed reply stands.
                log::warn!("could not fetch the stored Tachyon reply: {e}");
                return None;
            }
        };
        let empty = json!({});
        let message = data["messages"].as_array().and_then(|m| m.last()).unwrap_or(&empty);
        let text: String = message["agentMessageContents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["generationStep"] == "OUTPUT")
            .filter_map(|c| c["text"].as_str())
            .collect();
        let mut pages: Vec<WebPage> = Vec::new();
        for reference in message["references"].as_array().into_iter().flatten() {
            let Some(url) = reference["id"].as_str().filter(|u| !u.is_empty()) else { continue };
            if reference["type"] == "web" && !pages.iter().any(|p| p.url == url) {
                let title = reference["displayTitle"].as_str().filter(|t| !t.is_empty()).unwrap_or(url);
                pages.push(WebPage { url: url.into(), title: title.into() });
            }
        }
        Some((text, pages))
    }

    async fn messages(&self, session_id: &str) -> Result<Value, TachyonError> {
        self.call_json(Method::GET, &self.ws(&format!("/agent-sessions/{session_id}/messages")), None).await
    }

    /// Take the session's last exchange (a message and its reply) back out of the chat. Tachyon
    /// refuses (409) while that reply is still being generated, and nothing stops the generating
    /// (a failed message can be taken out): this waits for it, at most `limit`.
    pub async fn delete_latest(&self, session_id: &str, limit: Duration) -> Result<(), TachyonError> {
        let url = self.ws(&format!("/agent-sessions/{session_id}/messages/latest"));
        let deadline = Instant::now() + limit;
        loop {
            match self.call(Method::DELETE, &url, None).await {
                Ok(_) => return Ok(()),
                Err(e) if e.status == 409 && Instant::now() < deadline => tokio::time::sleep(self.inner.poll_every).await,
                Err(e) => return Err(e),
            }
        }
    }

    /// Send a message in a session (`payload` is the message-requests body) and yield its agent
    /// events: initialized / output / thinking / tool_call / error / generated_file, until Tachyon
    /// has finished it. Dropping the stream closes the connection (Tachyon still finishes).
    pub async fn stream_chat(&self, session_id: &str, payload: &Value) -> Result<EventStream, TachyonError> {
        // Listen before sending: the events start right away and are not kept for late listeners.
        let address = self.subscribe_url(session_id).await?;
        let socket = match self.listen(&address).await {
            Ok(socket) => Some(socket),
            Err(e) => {
                // The message can still go out: its reply is read once Tachyon has stored it.
                log::warn!("{e}; sending the message anyway and reading the reply when it is done");
                None
            }
        };
        let url = self.ws(&format!("/agent-sessions/{session_id}/messages/message-requests"));
        let sent = self.call_json(Method::POST, &url, Some(payload)).await?;
        let Some(message_id) = sent["agentSessionMessageId"].as_str().filter(|id| !id.is_empty()) else {
            return Err(TachyonError::of(502, crate::problem::Problem::new("tachyon.no_message_id").because(&sent)));
        };
        let (client, session, limit) = (self.clone(), session_id.to_string(), self.inner.settings.timeout);
        Ok(match socket {
            Some(socket) => Box::pin(message_events(client, session, Listener::new(socket, message_id, limit))),
            None => Box::pin(stored_events(client, session, message_id.to_string(), limit)),
        })
    }

    /// Without (or after losing) the connection: wait at most `limit` for the message to be
    /// FINISHED or FAILED, and return it as stored.
    async fn wait_until_done(&self, session_id: &str, message_id: &str, limit: Duration) -> Result<Value, TachyonError> {
        let deadline = Instant::now() + limit;
        loop {
            let data = self.messages(session_id).await?;
            let message = data["messages"].as_array().into_iter().flatten().find(|m| m["id"] == message_id);
            match message {
                Some(m) if matches!(str_of(&m["agentMessageStatus"]), FINISHED | FAILED) => return Ok(m.clone()),
                _ if Instant::now() >= deadline => {
                    return Err(TachyonError::of(504, crate::problem::Problem::new("tachyon.reply_timeout")));
                }
                _ => tokio::time::sleep(self.inner.poll_every).await,
            }
        }
    }
}

/// The events of a message nobody listened to (no connection): once it is done, rebuilt from the
/// stored copy.
fn stored_events(client: TachyonClient, session_id: String, message_id: String, limit: Duration) -> impl Stream<Item = Result<Value, TachyonError>> + Send {
    async_stream::stream! {
        match client.wait_until_done(&session_id, &message_id, limit).await {
            Ok(message) => {
                for event in stored_message_events(&message) {
                    yield Ok(event);
                }
            }
            Err(e) => yield Err(e),
        }
    }
}

/// A stored message as the events that would have streamed it.
fn stored_message_events(message: &Value) -> Vec<Value> {
    let mut events = Vec::new();
    for content in message["agentMessageContents"].as_array().into_iter().flatten() {
        let event = match str_of(&content["generationStep"]) {
            "THINKING" => json!({"event_type": "thinking", "content": content["text"]}),
            "OUTPUT" => json!({"event_type": "output", "content": content["text"]}),
            "TOOL_CALL" => {
                let arguments = match &content["toolArguments"] {
                    Value::String(text) => serde_json::from_str(text).unwrap_or_else(|_| json!(text)),
                    arguments => arguments.clone(),
                };
                json!({"event_type": "tool_call", "tool_name": content["toolName"], "tool_arguments": arguments})
            }
            "ERROR" => json!({"event_type": "error", "error_code": content["errorCode"]}),
            _ => continue,
        };
        events.push(without_nulls(event));
    }
    if message["agentMessageStatus"] == FAILED && !events.iter().any(|e| e["event_type"] == "error") {
        events.push(json!({"event_type": "error"}));
    }
    events
}

fn without_nulls(mut event: Value) -> Value {
    if let Some(fields) = event.as_object_mut() {
        fields.retain(|_, value| !value.is_null());
    }
    event
}

#[cfg(test)]
mod tests;
