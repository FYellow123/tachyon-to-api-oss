//! The response: Anthropic events as server-sent events (with pings while Tachyon is silent),
//! or folded into one JSON message.

use std::collections::HashMap;
use std::convert::Infallible;
use std::time::Duration;

use axum::body::Bytes;
use futures_util::{Stream, StreamExt};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::{error_type, InFlight, INTERRUPTED};
use crate::i18n;
use crate::json::str_of;
use crate::requests::{State as RequestState, Track};
use crate::tachyon::{EventStream, TachyonError};

const PING: Duration = Duration::from_secs(15);

/// Logs a response that ended before it finished (the client went away or the app quit).
pub(super) struct Unfinished {
    track: Track,
    finished: bool,
    forced: bool,
}

impl Unfinished {
    pub(super) fn new(track: Track) -> Self {
        Self { track, finished: false, forced: false }
    }

    /// The request was answered, or is another guard's from here on.
    pub(super) fn done(&mut self) {
        self.finished = true;
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        if self.forced {
            log::info!("[{}] interrupted: the app is quitting", self.track.id());
            self.track.finish(RequestState::Interrupted, |_| {});
        } else if !self.finished {
            log::info!("[{}] client disconnected before the response finished", self.track.id());
            self.track.finish(RequestState::Disconnected, |_| {});
        }
    }
}

fn sse_bytes(event: &Value) -> Result<Bytes, Infallible> {
    Ok(Bytes::from(format!("event: {}\ndata: {event}\n\n", str_of(&event["type"]))))
}

/// Serialize events as SSE, inserting pings while Tachyon is silent.
///
/// Dropping the stream (the client disconnected) drops the events with it, which closes the
/// Tachyon connection and deletes the chat.
pub(super) fn sse(
    mut events: EventStream,
    track: Track,
    force: CancellationToken,
    in_flight: InFlight,
) -> impl Stream<Item = Result<Bytes, Infallible>> + Send {
    // Made here, not in the stream: a body that is dropped before it is first polled ends its record too.
    let state = Unfinished::new(track);
    async_stream::stream! {
        let _in_flight = in_flight;
        let mut state = state;
        loop {
            let next = tokio::select! {
                next = tokio::time::timeout(PING, events.next()) => Some(next),
                () = force.cancelled() => None,
            };
            let Some(next) = next else {
                state.forced = true;
                yield sse_bytes(&json!({"type": "error", "error": {"type": "api_error", "message": INTERRUPTED}}));
                break;
            };
            match next {
                Err(_) => yield sse_bytes(&json!({"type": "ping"})),
                Ok(None) => {
                    state.finished = true;
                    break;
                }
                Ok(Some(Ok(event))) => yield sse_bytes(&event),
                Ok(Some(Err(e))) => {
                    log::warn!("tachyon error mid-stream {}: {}", e.status, e.message);
                    state.finished = true;
                    state.track.fail(&e);
                    let message = i18n::error_message(&e);
                    yield sse_bytes(&json!({"type": "error", "error": {"type": error_type(e.status), "message": message}}));
                    break;
                }
            }
        }
    }
}

/// Fold streaming events back into a non-streaming Messages response.
pub(super) async fn collect(mut events: EventStream) -> Result<Value, TachyonError> {
    let mut message = json!({});
    let mut blocks: Vec<Value> = Vec::new();
    let mut for_json: HashMap<usize, String> = HashMap::new();
    while let Some(event) = events.next().await {
        let event = event?;
        let index = event["index"].as_u64().unwrap_or_default() as usize;
        match str_of(&event["type"]) {
            "message_start" => message = event["message"].clone(),
            "content_block_start" => blocks.push(event["content_block"].clone()),
            "content_block_delta" => {
                let (block, delta) = (&mut blocks[index], &event["delta"]);
                let append = |block: &mut Value, key: &str, more: &Value| match &mut block[key] {
                    Value::String(text) => text.push_str(str_of(more)),
                    other => *other = json!(str_of(more)),
                };
                match str_of(&delta["type"]) {
                    "text_delta" => append(block, "text", &delta["text"]),
                    "thinking_delta" => append(block, "thinking", &delta["thinking"]),
                    "signature_delta" => block["signature"] = delta["signature"].clone(),
                    "input_json_delta" => for_json.entry(index).or_default().push_str(str_of(&delta["partial_json"])),
                    _ => {}
                }
            }
            "content_block_stop" => {
                if let Some(raw) = for_json.remove(&index) {
                    let raw = if raw.is_empty() { "{}".to_string() } else { raw };
                    blocks[index]["input"] = serde_json::from_str(&raw)
                        .map_err(|e| TachyonError::of(502, crate::problem::Problem::new("tachyon.tool_json").because(e)))?;
                }
            }
            "message_delta" => {
                for (key, value) in event["delta"].as_object().into_iter().flatten() {
                    message[key] = value.clone();
                }
                message["usage"]["output_tokens"] = event["usage"]["output_tokens"].clone();
            }
            _ => {}
        }
    }
    message["content"] = Value::Array(blocks);
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::test_support::*;
    use crate::server::translate::translate;
    use crate::testing::{output, FakeTachyon};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    struct DropFlag(Arc<AtomicBool>);

    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn client_disconnect_closes_the_upstream() {
        let fake = FakeTachyon::start().await;
        let proxy = proxy_for(&fake);
        let closed = Arc::new(AtomicBool::new(false));
        let flag = DropFlag(closed.clone());
        let upstream: EventStream = Box::pin(async_stream::stream! {
            let _flag = flag;
            yield Ok(output("partial"));
            std::future::pending::<()>().await; // Tachyon still generating
        });
        let body = sse(translate(upstream, plan().into(), None), Track::detached("t"), proxy.force.clone(), InFlight::new(&proxy));
        let mut body = Box::pin(body);
        assert!(body.next().await.is_some()); // message_start
        assert_eq!(proxy.in_flight(), 1);
        drop(body);
        assert!(closed.load(Ordering::SeqCst));
        assert_eq!(proxy.in_flight(), 0);
    }

    #[tokio::test]
    async fn forced_quit_ends_the_stream_with_an_error() {
        let fake = FakeTachyon::start().await;
        let proxy = proxy_for(&fake);
        let upstream: EventStream = Box::pin(async_stream::stream! {
            yield Ok(output("partial"));
            std::future::pending::<()>().await;
        });
        let body = sse(translate(upstream, plan().into(), None), Track::detached("t"), proxy.force.clone(), InFlight::new(&proxy));
        let force = proxy.force.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            force.cancel();
        });
        let chunks: Vec<Bytes> = body.map(Result::unwrap).collect().await;
        let last = String::from_utf8(chunks.last().unwrap().to_vec()).unwrap();
        assert!(last.starts_with("event: error") && last.contains(INTERRUPTED), "{last}");
    }
}
