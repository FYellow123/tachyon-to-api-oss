//! The Web PubSub connection a chat turn's reply events come over: its address, the WebSocket
//! handshake through the HTTP client, and waiting until the service has connected it.

use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{CONNECTION, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, SEC_WEBSOCKET_PROTOCOL, SEC_WEBSOCKET_VERSION, UPGRADE};
use reqwest::Method;
use serde_json::Value;
use tokio_tungstenite::tungstenite::handshake::client::generate_key;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use app_shared::error_chain;
use crate::tachyon::{error_text, TachyonClient, TachyonError};
use super::Socket;
use crate::json::str_of;
use crate::problem::Problem;

/// The subprotocol of the web app's Web PubSub client: messages carry sequence ids to acknowledge.
const PROTOCOL: &str = "json.reliable.webpubsub.azure.v1";
/// The time to wait for the connection to be set up (its "connected" message).
const CONNECT_LIMIT: Duration = Duration::from_secs(30);
/// Each connection is a new tunnel through the corporate proxy, which sometimes refuses tunnels
/// (407) for several seconds: more attempts than other requests get (with the 1 s retry delay,
/// 15 s in all).
const SOCKET_ATTEMPTS: u32 = 6;

impl TachyonClient {
    /// Where the session's events are published (with an access token: never log it).
    pub(super) async fn subscribe_url(&self, session_id: &str) -> Result<String, TachyonError> {
        let data = self.call_json(Method::GET, &self.ws(&format!("/agent-sessions/{session_id}/subscribe-url")), None).await?;
        match data["subscribeUrl"].as_str() {
            Some(url) => Ok(url.to_string()),
            None => Err(TachyonError::of(502, Problem::new("events.no_address"))),
        }
    }

    /// A Web PubSub connection that receives the session's events.
    pub(super) async fn listen(&self, address: &str) -> Result<Socket, TachyonError> {
        let mut socket = self.open_socket(address).await?;
        match tokio::time::timeout(CONNECT_LIMIT, connected(&mut socket)).await {
            Ok(Ok(())) => Ok(socket),
            Ok(Err(why)) => Err(TachyonError::of(502, Problem::new("events.failed").within(why))),
            Err(_) => Err(TachyonError::of(504, Problem::new("events.not_ready"))),
        }
    }

    /// A WebSocket opened with the HTTP client (corporate proxy, certificates).
    pub(super) async fn open_socket(&self, address: &str) -> Result<Socket, TachyonError> {
        let url = http_url(address);
        let key = generate_key();
        let mut attempt = 0;
        let response = loop {
            let request = self
                .inner
                .sockets
                .get(&url)
                .header(CONNECTION, "Upgrade")
                .header(UPGRADE, "websocket")
                .header(SEC_WEBSOCKET_VERSION, "13")
                .header(SEC_WEBSOCKET_KEY, &key)
                .header(SEC_WEBSOCKET_PROTOCOL, PROTOCOL);
            match request.send().await {
                Ok(response) => break response,
                Err(e) => {
                    let connecting = e.is_connect();
                    let why = error_chain(&e.without_url()); // the address carries the access token
                    attempt += 1;
                    if !connecting || attempt == SOCKET_ATTEMPTS {
                        return Err(TachyonError::of(502, Problem::new("events.connect").because(why)));
                    }
                    log::warn!("cannot connect for Tachyon's reply events ({why}); retrying");
                    tokio::time::sleep(self.inner.retry_delay * attempt).await;
                }
            }
        };
        let status = response.status().as_u16();
        if status != 101 {
            let body = response.text().await.unwrap_or_default();
            let why = Problem::new("events.status").arg("status", status).because(error_text(&body));
            return Err(TachyonError::of(502, why));
        }
        let accept = response.headers().get(SEC_WEBSOCKET_ACCEPT).and_then(|v| v.to_str().ok());
        if accept != Some(derive_accept_key(key.as_bytes()).as_str()) {
            return Err(TachyonError::of(502, Problem::new("events.not_websocket")));
        }
        let upgraded = response
            .upgrade()
            .await
            .map_err(|e| TachyonError::of(502, Problem::new("events.upgrade").because_chain(&e.without_url())))?;
        Ok(WebSocketStream::from_raw_socket(upgraded, Role::Client, None).await)
    }
}

/// wss://… for reqwest, which opens the connection.
pub(super) fn http_url(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("wss://") {
        format!("https://{rest}")
    } else if let Some(rest) = url.strip_prefix("ws://") {
        format!("http://{rest}")
    } else {
        url.to_string()
    }
}

/// Wait for the service's "connected" message: from then on the session's events reach us.
async fn connected(socket: &mut Socket) -> Result<(), Problem> {
    while let Some(frame) = socket.next().await {
        match frame {
            Ok(Message::Text(text)) => {
                let message: Value = serde_json::from_str(text.as_str()).unwrap_or_default();
                match (str_of(&message["type"]), str_of(&message["event"])) {
                    ("system", "connected") => return Ok(()),
                    ("system", "disconnected") => return Err(Problem::new("events.refused").because(str_of(&message["message"]))),
                    _ => {}
                }
            }
            Ok(Message::Close(frame)) => return Err(Problem::new("events.closed").because(format!("{frame:?}"))),
            Ok(_) => {}
            Err(e) => return Err(Problem::new("events.broke").because(e)),
        }
    }
    Err(Problem::new("events.closed"))
}
