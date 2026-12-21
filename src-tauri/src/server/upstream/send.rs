//! Putting one message into the request's chat, and what to do when Tachyon does not take it:
//! a lower effort, the whole conversation in a new chat, or another chat.

use std::time::Instant;

use futures_util::StreamExt;
use serde_json::{json, Value};

use super::reply_len;
use crate::catalog::lower_effort;
use crate::server::plan::{head_payload, whole_opening, Head, Message};
use crate::server::sessions::Origin;
use crate::server::{Plan, Proxy};
use crate::tachyon::{EventStream, TachyonClient, TachyonError};

pub(super) enum Sent {
    /// The message is in the chat: the events of its reply.
    Reply { events: EventStream, tab_id: String, session_id: String },
    /// It is not: `out` (or the chat) changed, send again.
    Again,
}

/// What to do about a message Tachyon did not take.
#[derive(Debug, PartialEq)]
enum Recovery {
    /// An effort Tachyon does not accept for the model: one tier lower.
    LowerEffort,
    /// The kept chat cannot be used: the whole conversation goes into a new one.
    StartOver,
    /// The chat made ahead cannot be used: a new one.
    NewChat,
    /// Nothing to try: the error is the request's.
    GiveUp,
}

/// Where a message stood when Tachyon refused it.
struct Refused {
    status: u16,
    /// Its request names a reasoning effort.
    effort: bool,
    /// It was the turn's first: only that one can go into another chat instead.
    first: bool,
    /// Its chat was kept from the conversation's last turn.
    continues: bool,
    /// Nothing of the turn is in the chat (its head did not go ahead either).
    unsent: bool,
    /// Its chat was made for it, not ahead.
    fresh: bool,
}

fn recovery(refused: &Refused) -> Recovery {
    match refused.status {
        422 if refused.effort => Recovery::LowerEffort,
        404 | 409 if refused.first && refused.continues => Recovery::StartOver,
        404 | 409 if refused.first && refused.unsent && !refused.fresh => Recovery::NewChat,
        _ => Recovery::GiveUp,
    }
}

/// Send `out` into the plan's chat: its head first if the chat is new, then its message.
/// `lowered`: the effort `out` was lowered to after a 422, until Tachyon takes the message; only
/// then is it remembered for the model (a 422 for another reason would otherwise leave the model
/// without any effort until the app starts again).
pub(super) async fn send(
    proxy: &Proxy,
    tachyon: &TachyonClient,
    plan: &Plan,
    out: &mut Message,
    fresh: &mut bool,
    lowered: &mut Option<Option<&'static str>>,
) -> Result<Sent, TachyonError> {
    let lease = &plan.lease;
    let first = lease.unsent() && !out.resumed;
    let continues = lease.continues();
    let (tab_id, session_id, empty) = match lease.chat(tachyon, *fresh).await {
        Ok(chat) => chat,
        Err(e) if first && continues => return start_over(proxy, plan, out, &e).await,
        Err(e) => return Err(e),
    };
    let sending = async {
        if empty && let Some(head) = &out.head {
            send_head(proxy, tachyon, plan, &session_id, head, &out.payload).await?;
        }
        tachyon.stream_chat(&session_id, &out.payload).await
    };
    let error = match sending.await {
        Ok(events) => {
            lease.sent(&out.payload, &out.attachments);
            if let Some(cap) = lowered.take() {
                proxy.effort_caps.lock().expect("effort caps lock").insert(plan.model.clone(), cap);
            }
            return Ok(Sent::Reply { events, tab_id, session_id });
        }
        Err(e) => e,
    };
    let refused = Refused {
        status: error.status,
        effort: out.payload.get("reasoningEffort").is_some_and(Value::is_string),
        first,
        continues,
        unsent: lease.unsent(),
        fresh: *fresh,
    };
    match recovery(&refused) {
        Recovery::LowerEffort => {
            *lowered = Some(lower_rejected_effort(plan, &mut out.payload, &error));
            Ok(Sent::Again)
        }
        Recovery::StartOver => {
            *lowered = None; // the whole conversation goes out at the request's own effort again
            start_over(proxy, plan, out, &error).await
        }
        Recovery::NewChat => {
            log::warn!("[{}] Tachyon chat unusable ({} {}); retrying in a new chat", plan.request_id, error.status, error.message);
            lease.abandon();
            *fresh = true;
            Ok(Sent::Again)
        }
        Recovery::GiveUp => Err(error),
    }
}

/// The kept chat cannot be used (deleted in the web UI, or its last turn cannot be taken back):
/// the whole conversation goes into a new one.
async fn start_over(proxy: &Proxy, plan: &Plan, out: &mut Message, error: &TachyonError) -> Result<Sent, TachyonError> {
    log::warn!(
        "[{}] the kept Tachyon chat cannot be used ({} {}); sending the whole conversation to a new one",
        plan.request_id, error.status, error.message
    );
    plan.lease.abandon();
    if let Some(whole) = whole_opening(proxy, plan).await? {
        *out = whole;
    }
    plan.track.update(|r| r.chat = Some(Origin::Unusable.name().to_string()));
    Ok(Sent::Again)
}

/// Send a new chat its head (the client's system prompt and tools) as a message of its own and
/// wait for the reply, which is of no use. When no chat sent this head lately, the other new
/// chats with the same head wait until this one has: they read it from the cache then.
async fn send_head(
    proxy: &Proxy,
    tachyon: &TachyonClient,
    plan: &Plan,
    session_id: &str,
    head: &Head,
    payload: &Value,
) -> Result<(), TachyonError> {
    let turn = proxy.sessions.head_turn(&head.key).await;
    let started = Instant::now();
    let message = head_payload(head, payload, &plan.model);
    let mut events = tachyon.stream_chat(session_id, &message).await?;
    plan.lease.sent(&message, &[]);
    let mut reply_bytes = 0;
    while let Some(event) = events.next().await {
        let event = event?;
        if event["event_type"] == "error" {
            return Err(TachyonError::agent(&event));
        }
        reply_bytes += reply_len(&event);
    }
    plan.lease.replied(reply_bytes);
    log::info!(
        "[{}] the system prompt and tools went ahead as a message of their own ({} chars, {:.1}s{})",
        plan.request_id,
        head.text.chars().count(),
        started.elapsed().as_secs_f64(),
        if turn.is_some() { ", first in a while" } else { "" },
    );
    if let Some(turn) = turn {
        turn.sent();
    }
    Ok(())
}

/// After Tachyon rejected the request's effort (422): one tier lower in `payload` (or none).
/// Returns that tier.
fn lower_rejected_effort(plan: &Plan, payload: &mut Value, error: &TachyonError) -> Option<&'static str> {
    let effort = payload.get("reasoningEffort").and_then(Value::as_str).map(str::to_string)?;
    let lower = lower_effort(Some(&effort));
    log::warn!(
        "[{}] Tachyon rejected effort {effort} for {} ({}); retrying with {}",
        plan.request_id,
        plan.model,
        error.message,
        lower.unwrap_or("no effort")
    );
    let object = payload.as_object_mut().expect("payload is an object");
    match lower {
        Some(lower) => object.insert("reasoningEffort".into(), json!(lower)),
        None => object.remove("reasoningEffort"),
    };
    lower
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_message_is_retried_only_where_that_can_help() {
        let at = |status, effort, first, continues, unsent, fresh| recovery(&Refused { status, effort, first, continues, unsent, fresh });
        // An effort Tachyon does not take: lowered, wherever the message stood.
        assert_eq!(at(422, true, false, false, false, true), Recovery::LowerEffort);
        assert_eq!(at(422, true, true, true, true, false), Recovery::LowerEffort);
        assert_eq!(at(422, false, true, true, true, false), Recovery::GiveUp);
        // The chat is gone: the turn's first message goes into another one...
        for status in [404, 409] {
            assert_eq!(at(status, true, true, true, true, false), Recovery::StartOver);
            assert_eq!(at(status, false, true, true, false, true), Recovery::StartOver);
            assert_eq!(at(status, false, true, false, true, false), Recovery::NewChat);
            // ...once, and not after its head went in, nor a message that resumes the turn.
            assert_eq!(at(status, false, true, false, true, true), Recovery::GiveUp);
            assert_eq!(at(status, false, true, false, false, false), Recovery::GiveUp);
            assert_eq!(at(status, false, false, true, false, false), Recovery::GiveUp);
            assert_eq!(at(status, false, false, false, true, false), Recovery::GiveUp);
        }
        for status in [401, 403, 500, 502] {
            assert_eq!(at(status, true, true, true, true, false), Recovery::GiveUp);
        }
    }
}
