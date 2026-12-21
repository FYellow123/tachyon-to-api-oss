//! Test helpers: a fake Tachyon backend (wiremock, plus a WebSocket server standing in for
//! Azure Web PubSub) that records what the proxy did.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio_tungstenite::tungstenite::handshake::server::{Request as Handshake, Response as HandshakeReply};
use tokio_tungstenite::tungstenite::Message;
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use crate::tachyon::TachyonClient;

/// Served at /cat.png (as application/octet-stream).
pub const CAT: &[u8] = b"\x89PNG\r\n\x1a\ncat";
const WS: &str = "/api/v2/workspaces/ws";

/// A fresh, empty directory under the system temp directory.
pub fn temp_dir(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("tachyon-to-api-test-{}-{n}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A proxy that answers 407 to the first `refusals` requests for a tunnel, as the corporate one
/// does for a stretch, and opens the tunnel to nothing after that (the request then fails in
/// another way): (its address, how often it was asked).
pub async fn refusing_proxy(refusals: usize) -> (String, Arc<AtomicUsize>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(AtomicUsize::new(0));
    let counter = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let before = counter.fetch_add(1, Ordering::SeqCst);
            let mut request = [0; 1024];
            let _ = socket.read(&mut request).await;
            let answer = match before < refusals {
                true => "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: NTLM\r\nContent-Length: 0\r\n\r\n",
                false => "HTTP/1.1 200 Connection established\r\n\r\n",
            };
            let _ = socket.write_all(answer.as_bytes()).await;
        }
    });
    (address, asked)
}

/// How the fake answers a message request.
pub enum ChatReply {
    /// Accept it and send these events (content events, or status(…)), then FINISHED unless
    /// the list has a status.
    Events(Vec<Value>),
    /// Accept it, send these events and close the connection without a status.
    Lost(Vec<Value>),
    /// Reject it with this response.
    Http(ResponseTemplate),
}

impl From<ResponseTemplate> for ChatReply {
    fn from(response: ResponseTemplate) -> Self {
        ChatReply::Http(response)
    }
}

pub fn events(events: &[Value]) -> ChatReply {
    ChatReply::Events(events.to_vec())
}

pub fn output(text: &str) -> Value {
    json!({"event_type": "output", "content": text})
}

/// A status message ("FINISHED", "FAILED", "PROCESSING") for a script.
pub fn status(status: &str) -> Value {
    json!({"type": "agent_session_status", "status": status})
}

type ChatHandler = Box<dyn Fn(usize, &str, &Value) -> ChatReply + Send>;

/// What the fake's WebSocket task sends: a frame, or None to close the connection.
type Outgoing = Option<Message>;

#[derive(Default)]
pub struct FakeState {
    /// Message requests in order: (session id, payload).
    pub chats: Vec<(String, Value)>,
    pub deleted: Vec<String>,
    /// The sessions whose last exchange was taken back out (DELETE messages/latest), in order.
    pub taken_back: Vec<String>,
    /// DELETE messages/latest answers 409 (the reply is still being generated) this many times.
    pub busy: usize,
    /// What GET messages returns: (output text, [(url, title)]); None = HTTP 500.
    pub stored: Option<(String, Vec<(String, String)>)>,
    /// The stored message's status ("" = FINISHED)…
    pub stored_status: &'static str,
    /// …after this many lookups that find it PROCESSING.
    pub pending_polls: usize,
    /// (session id, tabs deleted by then) per GET messages.
    pub looked_up: Vec<(String, Vec<String>)>,
    /// Send every event twice (as Web PubSub may after a reconnect).
    pub resend: bool,
    /// Replaces the WebSocket address subscribe-url gives.
    pub subscribe_url: Option<String>,
    pub uploads: Vec<(Vec<u8>, String)>,
    pub persisted: Vec<Value>,
    /// Files that still exist (None = all).
    pub alive: Option<HashSet<String>>,
    pub models: Vec<Value>,
    tabs: usize,
    upload_urls: usize,
    base: String,
    socket_base: String,
    chat: Option<ChatHandler>,
    /// The open WebSocket of each session.
    sockets: HashMap<String, UnboundedSender<Outgoing>>,
    last_message: String,
}

impl FakeState {
    pub fn payloads(&self) -> Vec<Value> {
        self.chats.iter().map(|(_, p)| p.clone()).collect()
    }

    pub fn user_messages(&self) -> Vec<String> {
        self.chats.iter().map(|(_, p)| p["userMessage"].as_str().unwrap_or_default().to_string()).collect()
    }

    /// Accept message request `n` of `session`: send `events` over its WebSocket (if one listens).
    fn accept(&mut self, n: usize, session: &str, events: Vec<Value>, finish: bool) -> ResponseTemplate {
        let message_id = format!("message{n}");
        self.last_message = message_id.clone();
        let accepted = ResponseTemplate::new(200).set_body_json(json!({
            "agentSessionMessageId": message_id, "subscribeUrl": "", "channelId": "c", "correlationId": "x",
        }));
        let Some(socket) = self.sockets.get(session) else { return accepted };
        let has_status = events.iter().any(|e| e["type"] == "agent_session_status");
        let tail = (finish && !has_status).then(|| status("FINISHED"));
        for (i, event) in events.into_iter().chain(tail).enumerate() {
            let mut data = event;
            if data.get("type").is_none() {
                data["type"] = json!("agent_session_content_event");
            }
            if data.get("agent_session_message_id").is_none() {
                data["agent_session_message_id"] = json!(message_id);
            }
            let frame = json!({"type": "message", "from": "group", "group": session, "dataType": "json",
                               "data": data, "sequenceId": i + 1});
            for _ in 0..if self.resend { 2 } else { 1 } {
                let _ = socket.send(Some(Message::text(frame.to_string())));
            }
        }
        if !finish {
            let _ = socket.send(None);
        }
        accepted
    }
}

pub struct FakeTachyon {
    pub server: MockServer,
    state: Arc<Mutex<FakeState>>,
}

impl FakeTachyon {
    pub async fn start() -> Self {
        let server = MockServer::start().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let state = Arc::new(Mutex::new(FakeState {
            base: server.uri(),
            socket_base: format!("ws://{}", listener.local_addr().unwrap()),
            models: ["CLAUDE_OPUS_5_5", "CLAUDE_HAIKU_5_5", "GPT_6_LUNA"]
                .iter()
                .map(|m| json!({"aiServiceType": m, "isAvailableForChat": true}))
                .collect(),
            ..FakeState::default()
        }));
        let shared = state.clone();
        Mock::given(any()).respond_with(move |r: &Request| respond(&shared, r)).mount(&server).await;
        tokio::spawn(serve_sockets(listener, state.clone()));
        Self { server, state }
    }

    pub fn uri(&self) -> String {
        self.server.uri()
    }

    pub fn state(&self) -> MutexGuard<'_, FakeState> {
        self.state.lock().unwrap()
    }

    pub fn client(&self) -> TachyonClient {
        TachyonClient::for_tests(&self.uri())
    }

    /// handler(call index, session id, payload) answers each message request.
    pub fn on_chat(&self, handler: impl Fn(usize, &str, &Value) -> ChatReply + Send + 'static) {
        self.state().chat = Some(Box::new(handler));
    }

    /// Answer the message requests with these event lists, in order.
    pub fn script(&self, scripts: Vec<Vec<Value>>) {
        self.on_chat(move |n, _, _| match scripts.get(n) {
            Some(list) => events(list),
            None => ResponseTemplate::new(500).set_body_string("no script left").into(),
        });
    }
}

/// The Web PubSub stand-in: a WebSocket per session (at the address subscribe-url gives), opened
/// with a "connected" message; message requests send their events through it.
async fn serve_sockets(listener: tokio::net::TcpListener, state: Arc<Mutex<FakeState>>) {
    while let Ok((stream, _)) = listener.accept().await {
        let state = state.clone();
        tokio::spawn(async move {
            let mut session = String::new();
            #[allow(clippy::result_large_err)] // the error type is tungstenite's
            let pick = |request: &Handshake, mut reply: HandshakeReply| {
                let query = request.uri().query().unwrap_or_default();
                session = query.strip_prefix("session=").unwrap_or_default().to_string();
                if let Some(protocol) = request.headers().get("sec-websocket-protocol").cloned() {
                    reply.headers_mut().insert("sec-websocket-protocol", protocol);
                }
                Ok(reply)
            };
            let Ok(socket) = tokio_tungstenite::accept_hdr_async(stream, pick).await else { return };
            let (mut write, mut read) = socket.split();
            let (sender, mut outgoing) = unbounded_channel::<Outgoing>();
            state.lock().unwrap().sockets.insert(session, sender);
            let hello = json!({"type": "system", "event": "connected", "connectionId": "c", "userId": "u"});
            if write.send(Message::text(hello.to_string())).await.is_err() {
                return;
            }
            tokio::spawn(async move { while let Some(Ok(_)) = read.next().await {} }); // acks, pings
            while let Some(Some(frame)) = outgoing.recv().await {
                if write.send(frame).await.is_err() {
                    return;
                }
            }
            let _ = write.close().await;
        });
    }
}

fn respond(state: &Mutex<FakeState>, request: &Request) -> ResponseTemplate {
    let mut s = state.lock().unwrap();
    let path = request.url.path();
    let method = request.method.as_str();
    let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
    let ok = |value: Value| ResponseTemplate::new(200).set_body_json(value);
    if path == "/cat.png" {
        return ResponseTemplate::new(200).set_body_raw(CAT, "application/octet-stream");
    }
    if let Some(n) = path.strip_prefix("/blob/") {
        let mime = request.headers.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default();
        s.uploads.push((request.body.clone(), mime.to_string()));
        let _ = n;
        return ResponseTemplate::new(201);
    }
    let Some(rest) = path.strip_prefix(WS) else { return ResponseTemplate::new(404) };
    let session = rest.split('/').nth(2).unwrap_or_default().to_string(); // /agent-sessions/{id}/…
    match (method, rest) {
        ("GET", subscribe) if subscribe.ends_with("/subscribe-url") => {
            let url = s.subscribe_url.clone().unwrap_or_else(|| format!("{}/client/hubs/chat?session={session}", s.socket_base));
            ok(json!({"subscribeUrl": url}))
        }
        ("POST", send) if send.ends_with("/messages/message-requests") => {
            s.chats.push((session.clone(), body.clone()));
            let n = s.chats.len() - 1;
            let reply = match &s.chat {
                Some(handler) => handler(n, &session, &body),
                None => events(&[output("ok")]),
            };
            match reply {
                ChatReply::Events(list) => s.accept(n, &session, list, true),
                ChatReply::Lost(list) => s.accept(n, &session, list, false),
                ChatReply::Http(response) => response,
            }
        }
        ("POST", "/agent-session-tabs") => {
            let id = format!("tab{}", s.tabs);
            s.tabs += 1;
            ok(json!({"id": id}))
        }
        ("POST", "/agent-sessions") => {
            let tab = body["agentSessionTabId"].as_str().unwrap_or_default();
            ok(json!({"id": tab.replace("tab", "session")}))
        }
        ("DELETE", latest) if latest.ends_with("/messages/latest") => {
            if s.busy > 0 {
                s.busy -= 1;
                return ResponseTemplate::new(409).set_body_string(r#"{"detail": "Cannot delete a message in PROCESSING status"}"#);
            }
            s.taken_back.push(session);
            ResponseTemplate::new(204)
        }
        ("DELETE", tab) if tab.starts_with("/agent-session-tabs/") => {
            s.deleted.push(tab.rsplit('/').next().unwrap().to_string());
            ResponseTemplate::new(204)
        }
        ("GET", messages) if messages.ends_with("/messages") => {
            let deleted = s.deleted.clone();
            s.looked_up.push((session, deleted));
            let status = if s.pending_polls > 0 {
                s.pending_polls -= 1;
                "PROCESSING"
            } else if s.stored_status.is_empty() {
                "FINISHED"
            } else {
                s.stored_status
            };
            match &s.stored {
                None => ResponseTemplate::new(500),
                Some((text, pages)) => {
                    let references: Vec<Value> = pages
                        .iter()
                        .map(|(url, title)| json!({"type": "web", "id": url, "displayTitle": title}))
                        .collect();
                    let message = json!({
                        "id": s.last_message,
                        "agentMessageStatus": status,
                        "agentMessageContents": [{"generationStep": "OUTPUT", "text": text}],
                        "references": references,
                    });
                    ok(json!({"messages": [message]}))
                }
            }
        }
        ("POST", "/agent-session-files/upload-url") => {
            s.upload_urls += 1;
            let n = s.upload_urls;
            ok(json!({"uploadUrl": format!("{}/blob/{n}", s.base), "fileId": format!("file{n}")}))
        }
        ("POST", "/agent-session-files/persist") => {
            s.persisted.extend(body["files"].as_array().cloned().unwrap_or_default());
            ok(json!({}))
        }
        ("GET", "/files") => {
            let ids = request.url.query_pairs().filter(|(k, _)| k == "ids").map(|(_, v)| v.into_owned());
            let files: Vec<Value> = ids
                .filter(|id| s.alive.as_ref().is_none_or(|alive| alive.contains(id)))
                .map(|id| json!({"fileId": id}))
                .collect();
            ok(json!({"files": files}))
        }
        ("GET", "/models") => ok(Value::Array(s.models.clone())),
        ("GET", "/users/me") => ok(json!({"name": "me"})),
        _ => ResponseTemplate::new(404),
    }
}
