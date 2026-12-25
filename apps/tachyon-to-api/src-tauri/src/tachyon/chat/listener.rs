//! Reading one message's reply events from the Web PubSub connection (acknowledgements, pings,
//! the quiet limit), and what happens when the connection ends before the message does.

use std::time::Duration;

use futures_util::{SinkExt, Stream, StreamExt};
use serde_json::{json, Value};
use tokio::time::{Instant, Interval};
use tokio_tungstenite::tungstenite::Message;

use crate::tachyon::{TachyonClient, TachyonError};
use super::{Socket, FAILED, FINISHED};
use crate::json::str_of;

/// Like the web app's client: a ping every 20 s keeps the connection open while the model thinks.
const PING_EVERY: Duration = Duration::from_secs(20);
/// How often received messages are acknowledged (and pings and the quiet limit checked).
const TICK: Duration = Duration::from_secs(1);

/// The events of one message. When the connection ends before the message does, wait for
/// Tachyon to finish it: the stored reply then fills in what the events missed.
pub(super) fn message_events(client: TachyonClient, session_id: String, mut listener: Listener) -> impl Stream<Item = Result<Value, TachyonError>> + Send {
    async_stream::stream! {
        let lost = loop {
            match listener.next().await {
                Next::Event(event) => yield Ok(event),
                Next::Done { failed } => {
                    if failed && !listener.saw_error {
                        yield Ok(json!({"event_type": "error"}));
                    }
                    return;
                }
                Next::Lost(why) => break why,
            }
        };
        let (message_id, saw_error, limit) = (listener.message_id.clone(), listener.saw_error, listener.quiet_limit);
        drop(listener);
        log::warn!("the connection for Tachyon's reply events ended early ({lost}); waiting for the reply to finish");
        match client.wait_until_done(&session_id, &message_id, limit).await {
            Ok(message) if message["agentMessageStatus"] == FAILED && !saw_error => yield Ok(json!({"event_type": "error"})),
            Ok(_) => {}
            Err(e) => yield Err(e),
        }
    }
}

enum Next {
    Event(Value),
    Done { failed: bool },
    Lost(String),
}

/// Reads one message's events from the session's connection, acknowledging what it received
/// and pinging the service (the reliable subprotocol expects both).
pub(super) struct Listener {
    socket: Socket,
    message_id: String,
    quiet_limit: Duration,
    ticks: Interval,
    last_event: Instant,
    last_ping: Instant,
    received: u64,
    acknowledged: u64,
    saw_error: bool,
}

enum Wake {
    Frame(Option<Result<Message, tokio_tungstenite::tungstenite::Error>>),
    Tick,
}

impl Listener {
    pub(super) fn new(socket: Socket, message_id: &str, quiet_limit: Duration) -> Self {
        let mut ticks = tokio::time::interval(TICK);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let now = Instant::now();
        Listener {
            socket,
            message_id: message_id.to_string(),
            quiet_limit,
            ticks,
            last_event: now,
            last_ping: now,
            received: 0,
            acknowledged: 0,
            saw_error: false,
        }
    }

    async fn next(&mut self) -> Next {
        loop {
            let wake = tokio::select! {
                frame = self.socket.next() => Wake::Frame(frame),
                _ = self.ticks.tick() => Wake::Tick,
            };
            let text = match wake {
                Wake::Tick => {
                    if self.last_event.elapsed() >= self.quiet_limit {
                        return Next::Lost(format!("no event for {} s", self.quiet_limit.as_secs()));
                    }
                    if let Err(e) = self.keep_alive().await {
                        return Next::Lost(format!("cannot write: {e}"));
                    }
                    continue;
                }
                Wake::Frame(None) => return Next::Lost("closed".into()),
                Wake::Frame(Some(Err(e))) => return Next::Lost(e.to_string()),
                Wake::Frame(Some(Ok(Message::Close(frame)))) => return Next::Lost(format!("closed: {frame:?}")),
                Wake::Frame(Some(Ok(Message::Text(text)))) => text,
                Wake::Frame(Some(Ok(_))) => continue, // pings are answered by tungstenite
            };
            let Ok(message) = serde_json::from_str::<Value>(text.as_str()) else {
                log::warn!("unreadable message from Tachyon's reply events: {}", text.chars().take(200).collect::<String>());
                continue;
            };
            if let Some(next) = self.receive(message) {
                return next;
            }
        }
    }

    fn receive(&mut self, message: Value) -> Option<Next> {
        match str_of(&message["type"]) {
            "message" => {}
            "system" if message["event"] == "disconnected" => {
                return Some(Next::Lost(format!("disconnected: {}", str_of(&message["message"]))));
            }
            _ => return None, // connected, ack, pong
        }
        if let Some(sequence) = message["sequenceId"].as_u64() {
            if sequence <= self.received {
                return None; // sent again
            }
            self.received = sequence;
        }
        let mut data = match &message["data"] {
            Value::String(text) => serde_json::from_str(text).unwrap_or_default(),
            data => data.clone(),
        };
        if data["agent_session_message_id"] != self.message_id.as_str() {
            return None;
        }
        self.last_event = Instant::now();
        log::trace!("reply event {} {}", str_of(&data["type"]), str_of(&data["event_type"]));
        match str_of(&data["type"]) {
            "agent_session_content_event" => {
                if data["event_type"] == "error" {
                    self.saw_error = true;
                }
                // The event as the SSE route sent it.
                if let Some(fields) = data.as_object_mut() {
                    fields.retain(|key, value| {
                        !value.is_null() && !matches!(key.as_str(), "type" | "agent_session_message_id" | "correlation_id")
                    });
                }
                Some(Next::Event(data))
            }
            "agent_session_status" => match str_of(&data["status"]) {
                FINISHED => Some(Next::Done { failed: false }),
                FAILED => Some(Next::Done { failed: true }),
                _ => None,
            },
            _ => None, // agent_session_contents_replaced
        }
    }

    async fn keep_alive(&mut self) -> Result<(), tokio_tungstenite::tungstenite::Error> {
        if self.received > self.acknowledged {
            let ack = json!({"type": "sequenceAck", "sequenceId": self.received});
            self.socket.send(Message::text(ack.to_string())).await?;
            self.acknowledged = self.received;
        }
        if self.last_ping.elapsed() >= PING_EVERY {
            self.socket.send(Message::text(r#"{"type":"ping"}"#)).await?;
            self.last_ping = Instant::now();
        }
        Ok(())
    }
}
