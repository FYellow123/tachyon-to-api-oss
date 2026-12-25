//! The Tachyon side of a turn: the chat the request goes into (kept from the conversation's last
//! turn, or a new one), retried with a lower effort, after a native call to a client tool, or in
//! another chat; then the stored reply for what the stream dropped.

mod send;

use std::sync::Arc;
use std::time::Duration;

use futures_util::{stream, StreamExt};
use serde_json::{json, Value};

use super::plan::{whole_opening, Message};
use super::sessions::note_payload;
use super::{plain, Plan, Proxy};
use crate::json::str_of;
use crate::prompt::{follow_up, NATIVE_CALL_CORRECTION, NATIVE_CALL_FOLLOW_UP};
use crate::tachyon::{EventStream, TachyonClient, TachyonError};
use send::{send, Sent};

pub(super) const WEB_REFERENCES: &str = "web_references"; // event added by chat_events: the pages the web search used
/// How long a kept chat's reply is waited for after it made a native call to a client tool
/// (it cannot be stopped, and the chat takes no message before it has ended).
const NATIVE_CALL_WAIT: Duration = Duration::from_secs(60);

/// Start the Tachyon stream and wait for its first event, so auth/HTTP errors surface as a
/// proper error response instead of a broken 200 stream.
pub(super) async fn open_upstream(proxy: Arc<Proxy>, plan: Arc<Plan>, message: Message) -> Result<EventStream, TachyonError> {
    let mut events = chat_events(proxy, plan, message);
    match events.next().await {
        None => Err(TachyonError::of(502, crate::problem::Problem::new("tachyon.empty_stream"))),
        Some(Err(e)) => Err(e),
        Some(Ok(first)) => Ok(Box::pin(stream::once(async { Ok(first) }).chain(events))),
    }
}

fn is_client_tool(name: &Value, client_tools: &std::collections::BTreeSet<String>) -> bool {
    name.as_str().is_some_and(|name| client_tools.iter().any(|t| t.eq_ignore_ascii_case(name)))
}

/// What an event of a reply adds to its chat, in bytes: its output and its thinking.
fn reply_len(event: &Value) -> usize {
    match str_of(&event["event_type"]) {
        "output" | "thinking" => str_of(&event["content"]).len(),
        _ => 0,
    }
}

/// Send the message into the plan's chat (the request's lease has it: a chat kept for the
/// conversation, or a new one) and yield the reply's events, trying again in these cases:
///
/// - Tachyon rejects the request with 422 while a reasoning effort is set (an effort it does not
///   accept for the model): one tier lower, down to no effort at all, and remember the accepted
///   tier for later requests.
/// - Some models (notably Claude Opus) try the client's tools through Tachyon's native function
///   calling, where they can only fail with "Tool not found". The first such call ends the
///   attempt. In a chat that is kept, the reply is waited out and the model told in the same
///   chat (the conversation so far is read from the cache); otherwise, or when the reply does
///   not end in time, the turn is tried once more in a new chat with a correction appended.
/// - A chat made ahead is unusable (404/409, e.g. deleted in the web UI): use a new one. A kept
///   chat that is unusable: a new one with the whole conversation.
///
/// A chat that is the first to reference an attachment stays (it keeps the file alive). After
/// the stream, the stored reply is fetched: output the stream dropped is sent as one more output
/// event, and when the client asked for a web search, a WEB_REFERENCES event lists the pages used.
fn chat_events(proxy: Arc<Proxy>, plan: Arc<Plan>, message: Message) -> EventStream {
    Box::pin(async_stream::stream! {
        let tachyon = proxy.tachyon();
        let lease = &plan.lease;
        let mut out = message; // what is sent next: changed by each retry
        let (mut corrected, mut fresh, mut lowered) = (false, false, None);
        loop {
            let (mut events, tab_id, session_id) = match send(&proxy, &tachyon, &plan, &mut out, &mut fresh, &mut lowered).await {
                Ok(Sent::Reply { events, tab_id, session_id }) => (events, tab_id, session_id),
                Ok(Sent::Again) => continue,
                Err(e) => {
                    yield Err(e);
                    return;
                }
            };
            let (mut native_call, mut started, mut streamed, mut reply_bytes) = (None, false, String::new(), 0);
            while let Some(event) = events.next().await {
                let event = match event {
                    Ok(event) => event,
                    Err(e) => {
                        yield Err(e);
                        return;
                    }
                };
                if !started {
                    started = true;
                    if !out.attachments.is_empty() && proxy.store.claim(&tab_id, &out.attachments) {
                        lease.holds_file();
                    }
                }
                if !corrected && event["event_type"] == "tool_call" && is_client_tool(&event["tool_name"], &plan.prompt.tool_names) {
                    native_call = Some(plain(&event["tool_name"]));
                    break;
                }
                if event["event_type"] == "output" {
                    streamed.push_str(str_of(&event["content"]));
                }
                reply_bytes += reply_len(&event);
                yield Ok(event);
            }
            let Some(name) = native_call else {
                drop(events);
                // Before the chat is deleted.
                for event in stored_reply_events(&tachyon, &session_id, &streamed, &plan).await {
                    reply_bytes += reply_len(&event);
                    yield Ok(event);
                }
                lease.replied(reply_bytes);
                return;
            };
            corrected = true;
            // A message that resumes the turn cannot move to another chat: it waits in any case.
            if (lease.keeps() || out.resumed) && ended_in_time(&mut events, &mut reply_bytes).await {
                log::warn!(
                    "[{}] model called client tool {name:?} via Tachyon's native function calling; telling it in the same chat",
                    plan.request_id
                );
                lease.replied(reply_bytes);
                let note = follow_up(&NATIVE_CALL_FOLLOW_UP.replace("{name}", &name));
                out = Message { head: None, payload: note_payload(&out.payload, &note), attachments: Vec::new(), resumed: out.resumed };
                continue;
            }
            drop(events);
            if out.resumed {
                yield Err(TachyonError::of(502, crate::problem::Problem::new("tachyon.native_call").arg("name", &name)));
                return;
            }
            log::warn!(
                "[{}] model called client tool {name:?} via Tachyon's native function calling; retrying with a correction",
                plan.request_id
            );
            lease.abandon();
            match whole_opening(&proxy, &plan).await {
                Ok(Some(whole)) => out = whole,
                Ok(None) => {} // `out` is the whole conversation already
                Err(e) => {
                    yield Err(e);
                    return;
                }
            }
            let correction = NATIVE_CALL_CORRECTION.replace("{name}", &name);
            out.payload["userMessage"] = json!(format!("{}\n\n{correction}", str_of(&out.payload["userMessage"])));
        }
    })
}

/// After a native call to a client tool in a chat that is kept: wait for the reply to end (what
/// it still writes is of no use). False if it failed or took too long.
async fn ended_in_time(events: &mut EventStream, reply_bytes: &mut usize) -> bool {
    let rest = async {
        while let Some(event) = events.next().await {
            match event {
                Ok(event) if event["event_type"] != "error" => *reply_bytes += reply_len(&event),
                _ => return false,
            }
        }
        true
    };
    tokio::time::timeout(NATIVE_CALL_WAIT, rest).await.unwrap_or(false)
}

/// Events from the reply Tachyon stored: the output the stream dropped (`streamed` is what it
/// sent), and for a web search request the pages used (WEB_REFERENCES).
async fn stored_reply_events(tachyon: &TachyonClient, session_id: &str, streamed: &str, plan: &Plan) -> Vec<Value> {
    let mut events = Vec::new();
    let Some((text, pages)) = tachyon.stored_reply(session_id).await else { return events };
    if text.len() > streamed.len() && text.starts_with(streamed) {
        let missing = &text[streamed.len()..];
        log::info!(
            "[{}] the Tachyon stream dropped {} chars of output; sending them from the stored reply",
            plan.request_id,
            missing.chars().count()
        );
        events.push(json!({"event_type": "output", "content": missing}));
    }
    if !pages.is_empty() && plan.prompt.web_search {
        let references: Vec<Value> = pages.iter().map(|p| json!({"url": p.url, "title": p.title})).collect();
        events.push(json!({"event_type": WEB_REFERENCES, "references": references}));
    }
    events
}

#[cfg(test)]
mod tests;
