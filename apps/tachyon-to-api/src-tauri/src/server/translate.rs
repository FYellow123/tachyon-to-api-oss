//! Tachyon events -> Anthropic streaming events, for one client turn that may span several
//! Tachyon chats.

use std::sync::Arc;

use futures_util::{stream, StreamExt};
use serde_json::{json, Value};

use super::bridge::{resume, run_bridge_calls, Bridge};
use super::turn::{Seen, Turn, MAX_BRIDGE_ROUNDS};
use super::upstream::WEB_REFERENCES;
use super::{new_id, Plan, Proxy};
use crate::json::str_of;
use crate::prompt::{estimate_tokens, CONTINUE_AFTER_BRIDGE};
use crate::requests::State as RequestState;
use crate::tachyon::{EventStream, TachyonError};
use crate::toolcall::{Call, ToolCallParser};

/// Tachyon agent events -> Anthropic streaming events.
///
/// The turn may span several messages of its Tachyon chat, resumed by a note from the bridge:
/// when the model calls ATTACH_TOOL (the bridge attaches the files and shows a marker line to
/// the user), when it writes a <tool_call> block that can't be parsed or is cut off (answered
/// with an error), and when tool_choice demands a call the model didn't make. Also emulated
/// here: stop_sequences, and JSON-only replies for output_config.format (held back, then
/// extracted). At the end the chat is kept for the conversation's next turn (sessions.rs).
///
/// Without a proxy (tests) the turn is never resumed.
pub(super) fn translate(upstream: EventStream, plan: Arc<Plan>, proxy: Option<Arc<Proxy>>) -> EventStream {
    Box::pin(async_stream::stream! {
        yield Ok(message_start(&plan));
        let mut turn = Turn::new(&plan);
        let mut seen = Seen::default();
        let mut segment = upstream;
        let (mut rounds, mut choice_corrected) = (0, false);
        loop {
            let mut parser = ToolCallParser::default();
            let mut bridge: Vec<Bridge> = Vec::new(); // handled here, never forwarded to the client
            let can_bridge = proxy.is_some() && rounds < MAX_BRIDGE_ROUNDS;
            while let Some(event) = segment.next().await {
                let event = match event {
                    Ok(event) => event,
                    Err(e) => {
                        yield Err(e);
                        return;
                    }
                };
                match str_of(&event["event_type"]) {
                    "output" => {
                        let content = str_of(&event["content"]);
                        seen.output.push_str(content);
                        for e in turn.handle(parser.feed(content), &mut bridge, can_bridge) {
                            yield Ok(e);
                        }
                        if turn.stop.hit.is_some() {
                            break;
                        }
                    }
                    "thinking" => {
                        let content = str_of(&event["content"]);
                        seen.thinking.push_str(content);
                        if plan.show_thinking && bridge.is_empty() {
                            for e in turn.thinking(content) {
                                yield Ok(e);
                            }
                        }
                    }
                    "tool_call" => {
                        seen.builtin_call(&plan, &event);
                        for e in turn.searches(&plan, &event) {
                            yield Ok(e);
                        }
                    }
                    WEB_REFERENCES => seen.add_pages(&event),
                    "error" => {
                        yield Err(TachyonError::agent(&event));
                        return;
                    }
                    _ => {}
                }
            }
            if turn.stop.hit.is_none() {
                let mut events = turn.handle(parser.finish(), &mut bridge, can_bridge);
                events.extend(turn.flush_stop());
                for e in events {
                    yield Ok(e);
                }
            }
            segment = Box::pin(stream::empty()); // closes the Tachyon stream

            let Some(proxy) = proxy.as_ref() else { break };
            if turn.stop.hit.is_some() {
                break;
            }
            let (new, told, note) = if !bridge.is_empty() {
                let calls: Vec<Call> = bridge.iter().filter_map(|b| match b {
                    Bridge::Call(call) => Some(call.clone()),
                    Bridge::Bad { .. } => None,
                }).collect();
                let results = match run_bridge_calls(proxy, &plan, &calls).await {
                    Ok(results) => results,
                    Err(e) => {
                        yield Err(e);
                        return;
                    }
                };
                let (events, new, told) = turn.answer_bridge(&bridge, results, &plan.request_id);
                for e in events {
                    yield Ok(e);
                }
                if !turn.client_calls.is_empty() || rounds >= MAX_BRIDGE_ROUNDS {
                    break; // attached files are picked up again next turn via the markers
                }
                (new, told, CONTINUE_AFTER_BRIDGE.to_string())
            } else if let Some(note) = turn.tool_choice_note(&plan, choice_corrected, rounds) {
                choice_corrected = true;
                (Vec::new(), String::new(), note)
            } else {
                break;
            };
            rounds += 1;
            let dropped = turn.resumed();
            segment = match resume(proxy, &plan, &told, new, &note, dropped).await {
                Ok(segment) => segment,
                Err(e) => {
                    yield Err(e);
                    return;
                }
            };
        }
        drop(segment);

        for e in turn.finish_blocks(&plan, &seen) {
            yield Ok(e);
        }
        // The client has the reply (but for its last two events): its next request, which may
        // come right after them, finds the chat by the conversation with this reply.
        if let Some(digest) = &plan.digest && turn.stop.hit.is_none() {
            let mut digest = digest.clone();
            digest.message(&turn.reply());
            plan.lease.commit(digest.key(), turn.dropped);
        }
        plan.lease.settle();
        yield Ok(json!({
            "type": "message_delta",
            "delta": {"stop_reason": turn.stop_reason(), "stop_sequence": turn.stop.hit},
            "usage": {"output_tokens": estimate_tokens(&format!("{}{}", seen.output, seen.thinking))},
        }));
        yield Ok(json!({"type": "message_stop"}));
        report(&plan, &turn, &seen, rounds, proxy.as_deref());
    })
}

fn message_start(plan: &Plan) -> Value {
    json!({
        "type": "message_start",
        "message": {
            "id": format!("msg_{}", new_id()),
            "type": "message",
            "role": "assistant",
            "model": plan.client_model,
            "content": [],
            "stop_reason": null,
            "stop_sequence": null,
            "usage": {"input_tokens": plan.input_tokens, "output_tokens": 0},
        },
    })
}

/// Log the finished turn, close its record in the request log, and dump the output (debug mode).
fn report(plan: &Plan, turn: &Turn, seen: &Seen, rounds: usize, proxy: Option<&Proxy>) {
    let stop_reason = turn.stop_reason();
    log::info!(
        "[{}] done in {:.1}s | {stop_reason} | tool calls {} | bridge rounds {rounds} | output {} chars | thinking {} chars",
        plan.request_id,
        plan.started.elapsed().as_secs_f64(),
        turn.client_calls.len(),
        seen.output.chars().count(),
        seen.thinking.chars().count(),
    );
    plan.track.finish(RequestState::Done, |r| {
        r.stop_reason = Some(stop_reason.to_string());
        r.tool_calls = turn.client_calls.len();
        r.bridge_rounds = rounds;
        r.output_chars = seen.output.chars().count();
        r.thinking_chars = seen.thinking.chars().count();
        r.web_sources = seen.web_pages.len();
        r.sent_chars = plan.lease.sent_chars();
    });
    if let Some(proxy) = proxy {
        proxy.dump(&plan.request_id, "output", &[&seen.output, &seen.thinking]);
    }
}

#[cfg(test)]
mod tests;
