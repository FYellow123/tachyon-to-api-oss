//! Anthropic-compatible /v1/messages endpoint backed by the Tachyon web chat, and the Responses
//! API for Codex on top of the same steps (responses.rs).
//!
//! A request: plan.rs (model, effort, prompt, attachments) -> upstream.rs (a Tachyon chat, with
//! retries) -> translate.rs (Tachyon events -> Anthropic events; bridge.rs answers the calls the
//! bridge handles itself, blocks.rs builds the content blocks) -> sse.rs (streamed, or collected
//! into one message). /mcp is the MCP server for the company search (crates/knowledge).
//! onward.rs: the requests of a Claude Code or a Codex with its own login that are not Tachyon's.

mod blocks;
mod bridge;
#[cfg(debug_assertions)]
mod debug;
mod onward;
mod plan;
mod responses;
mod routes;
mod sessions;
mod sse;
#[cfg(test)]
mod test_support;
mod translate;
mod turn;
mod upstream;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::attachments::AttachmentStore;
use crate::catalog::EFFORTS;
use crate::config::Config;
use crate::i18n;
use app_shared::knowledge::protocol::Tell;
use app_shared::knowledge::remote::Remote;
use crate::requests::{write_dump, Observer, Record, Track};
use crate::tachyon::{TachyonClient, TachyonError};
use plan::Plan;

pub use app_shared::port::{bind, check_address, is_tachyon_proxy, AddressCheck, SERVICE};
pub use routes::router;
pub use sessions::Sessions;

pub const INTERRUPTED: &str = "interrupted: Tachyon to API is quitting";

/// What the server shares between requests.
pub struct Proxy {
    /// Replaced when the Tachyon settings change; a request keeps the client it started with.
    tachyon: RwLock<TachyonClient>,
    pub store: AttachmentStore,
    /// Replaced when the settings change; a request reads it once.
    cfg: RwLock<Arc<Config>>,
    /// Where [debug] enabled writes each request's prompt and raw output.
    dumps_dir: Option<PathBuf>,
    /// The trace log is on: the dumps are written as with [debug] enabled (see keep_dumps).
    tracing: AtomicBool,
    /// Highest effort Tachyon accepted for a model after rejecting a higher one (None = no effort).
    effort_caps: Mutex<HashMap<String, Option<&'static str>>>,
    in_flight: AtomicUsize,
    /// Cancelled to quit without waiting for the requests in progress.
    pub force: CancellationToken,
    /// Gets every change of a request's record (the app's request log).
    observer: OnceLock<Observer>,
    /// What answers /mcp (None: it could not be loaded; tests).
    knowledge: Option<Arc<Remote>>,
    /// Brings the app to the front (set once).
    pub on_show: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// The Tachyon chats kept for the conversations in progress (sessions.rs).
    pub sessions: Arc<Sessions>,
    /// Where the requests for the clients' own models go on to (onward.rs); made when the
    /// first one comes.
    onward: OnceLock<onward::Onward>,
}

impl Proxy {
    /// `knowledge`: the library that answers /mcp.
    /// `sessions_file`: where the kept chats' tabs are listed (None: nowhere).
    pub fn new(
        tachyon: TachyonClient,
        store: AttachmentStore,
        cfg: Arc<Config>,
        dumps_dir: Option<PathBuf>,
        knowledge: Option<Arc<Remote>>,
        sessions_file: Option<PathBuf>,
    ) -> Arc<Self> {
        Arc::new(Self {
            knowledge,
            tachyon: RwLock::new(tachyon),
            store,
            cfg: RwLock::new(cfg),
            dumps_dir,
            tracing: AtomicBool::new(false),
            effort_caps: Mutex::new(HashMap::new()),
            in_flight: AtomicUsize::new(0),
            force: CancellationToken::new(),
            observer: OnceLock::new(),
            sessions: Sessions::new(sessions_file),
            onward: OnceLock::new(),
            on_show: OnceLock::new(),
        })
    }

    fn onward(&self) -> &onward::Onward {
        self.onward.get_or_init(onward::Onward::real)
    }

    pub fn tachyon(&self) -> TachyonClient {
        self.tachyon.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Use another Tachyon client from now on; returns the previous one.
    pub fn set_tachyon(&self, client: TachyonClient) -> TachyonClient {
        std::mem::replace(&mut *self.tachyon.write().unwrap_or_else(|e| e.into_inner()), client)
    }

    pub fn cfg(&self) -> Arc<Config> {
        self.cfg.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_cfg(&self, cfg: Arc<Config>) {
        *self.cfg.write().unwrap_or_else(|e| e.into_inner()) = cfg;
        self.tell_settings();
    }

    /// Report every request's record to `observer` (set once).
    pub fn observe(&self, observer: Observer) {
        let _ = self.observer.set(observer);
    }

    /// The knowledge library follows the settings (and whether dumps are kept).
    fn tell_settings(&self) {
        if let Some(knowledge) = &self.knowledge {
            knowledge.tell(&Tell::Settings { settings: Box::new(crate::app::library_settings(&self.cfg(), self.dumping())) });
        }
    }

    fn track(&self, record: Record) -> Track {
        Track::new(record, self.observer.get().cloned())
    }

    /// Whether debug dumps are written now.
    fn dumping(&self) -> bool {
        self.dumps_dir.is_some() && (self.cfg().debug.enabled || self.tracing.load(Ordering::Relaxed))
    }

    /// While the trace log is on, every request's prompt and raw output are kept, as with
    /// [debug] enabled (the trace log's folder gets copies).
    pub fn keep_dumps(&self, tracing: bool) {
        self.tracing.store(tracing, Ordering::Relaxed);
        self.tell_settings();
    }

    /// /v1/messages requests not finished yet.
    pub fn in_flight(&self) -> usize {
        self.in_flight.load(Ordering::SeqCst)
    }

    fn cap_effort(&self, model: &str, effort: Option<&'static str>) -> Option<&'static str> {
        let effort = effort?;
        let rank = |e: &str| EFFORTS.iter().position(|x| *x == e);
        match self.effort_caps.lock().expect("effort caps lock").get(model) {
            None => Some(effort),
            Some(None) => None,
            Some(Some(cap)) => Some(if rank(effort) > rank(cap) { cap } else { effort }),
        }
    }

    /// Write a request's dump while dumps are kept; returns whether it was written.
    fn dump(&self, request_id: &str, name: &str, parts: &[&str]) -> bool {
        let Some(dir) = self.dumps_dir.as_ref().filter(|_| self.dumping()) else { return false };
        let text = parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join("\n\n===== thinking =====\n\n");
        write_dump(dir, request_id, name, &text)
    }
}

/// Counts a request as in flight until dropped (with the response body, for a stream).
struct InFlight(Arc<Proxy>);

impl InFlight {
    fn new(proxy: &Arc<Proxy>) -> Self {
        proxy.in_flight.fetch_add(1, Ordering::SeqCst);
        Self(proxy.clone())
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(1, Ordering::SeqCst);
    }
}

fn error_type(status: u16) -> &'static str {
    match status {
        400 => "invalid_request_error",
        401 => "authentication_error",
        403 => "permission_error",
        404 => "not_found_error",
        413 => "request_too_large",
        429 => "rate_limit_error",
        _ => "api_error",
    }
}

pub fn error_response(status: u16, message: &str) -> Response {
    let status = if status < 400 { 502 } else { status };
    let body = json!({"type": "error", "error": {"type": error_type(status), "message": message}});
    (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), Json(body)).into_response()
}

fn tachyon_error_response(e: &TachyonError) -> Response {
    error_response(e.status, &i18n::error_message(e))
}

/// The value as text: strings as they are, anything else as JSON ("" for null).
fn plain(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// A request's id in the request log, the dumps and the app's log: 8 hex characters.
fn request_id() -> String {
    new_id()[..8].to_string()
}

#[cfg(test)]
mod tests;
