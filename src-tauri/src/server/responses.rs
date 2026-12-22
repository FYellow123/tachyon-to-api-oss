//! The Responses API for Codex, in front of the same pipeline as /v1/messages: a request becomes
//! a Messages one (request.rs), and the events of its answer become Responses events (events.rs).
//!
//! Codex comes in one of two ways (routing/codex.rs):
//! - `/v1/responses`: it has no login of its own, and every request is Tachyon's;
//! - `/codex/…`: it keeps its own login. OpenAI's provider in it has this address, so everything
//!   it asks OpenAI for its models comes here with its own credential: the requests for
//!   Tachyon's models are answered here, the model list gets Tachyon's models added, and the
//!   rest goes on to OpenAI as it is (onward.rs), without a record.
//!
//! The address must not end with "/backend-api/codex": Codex then takes it for ChatGPT's own and
//! sends the requests to chatgpt.com whatever its host is (0.179).

mod events;
mod request;

use std::io::Read;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{OriginalUri, State};
use axum::http::{header, HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::onward::{self, To};
use super::routes::{answer, Dialect};
use super::{plain, Proxy};
use crate::catalog;
use crate::i18n;
use crate::json::str_of;
use crate::routing::{codex_models, codex_path_key, MODEL_PREFIX};
use crate::tachyon::{ErrorKind, EventStream, TachyonError};

/// Marks the summaries the proxy made, where OpenAI's are encrypted.
const MARK: &str = "tachyon-proxy";
/// A request's body unpacked; Codex's own are a few megabytes.
const MAX_BODY: u64 = 512 * 1024 * 1024;

/// What a Responses request needs for its answer.
pub(super) struct Shape {
    tools: request::Tools,
    compact: bool,
}

impl Shape {
    pub(super) fn events(self, events: EventStream) -> EventStream {
        events::respond(events, self.tools, self.compact)
    }
}

pub(super) use events::collect;

/// The status and the body a request that fails is answered with. Codex takes 401 and 403 as
/// its own login having run out (it gets a new token, or asks for a login): Tachyon's are 400,
/// whose message it shows as it is.
pub(super) fn failure(status: u16, message: &str, too_long: bool) -> (u16, Value) {
    let status = match status {
        401 | 403 => 400,
        status if status < 400 => 502,
        status => status,
    };
    (status, json!({"error": {"message": message, "type": super::error_type(status), "code": code(status, too_long)}}))
}

/// The error code: Codex compacts on the first, shows the message of the second and stops, and
/// tries again after any other.
fn code(status: u16, too_long: bool) -> &'static str {
    match status {
        _ if too_long => "context_length_exceeded",
        400..=499 if status != 429 => "invalid_prompt",
        _ => "tachyon_error",
    }
}

/// An error in the middle of a stream.
pub(super) fn failed_event(status: u16, message: &str, too_long: bool) -> Value {
    let (status, _) = failure(status, message, too_long);
    json!({"type": "response.failed", "response": {
        "object": "response", "status": "failed", "error": {"code": code(status, too_long), "message": message},
    }})
}

fn refuse(status: u16, message: &str) -> Response {
    let (status, body) = failure(status, message, false);
    (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), Json(body)).into_response()
}

/// POST /v1/responses.
pub(super) async fn create(State(proxy): State<Arc<Proxy>>, headers: HeaderMap, body: Bytes) -> Response {
    match unpacked(&headers, &body).as_deref().map(serde_json::from_slice::<Value>) {
        Some(Ok(request)) => tachyons(proxy, &headers, &request).await,
        _ => refuse(400, "request body is not valid JSON"),
    }
}

/// A request for one of Tachyon's models.
async fn tachyons(proxy: Arc<Proxy>, headers: &HeaderMap, request: &Value) -> Response {
    if request["previous_response_id"].is_string() {
        return refuse(400, "previous_response_id is not supported: send the whole conversation");
    }
    let request::Asked { body, tools, compact } = request::to_messages(request);
    answer(proxy, headers, body, Dialect::Responses(Shape { tools, compact })).await
}

/// The body as Codex wrote it: with a ChatGPT login it sends it packed (zstd).
fn unpacked<'a>(headers: &HeaderMap, body: &'a Bytes) -> Option<std::borrow::Cow<'a, [u8]>> {
    let encoding = headers.get(header::CONTENT_ENCODING).and_then(|v| v.to_str().ok()).unwrap_or_default();
    match encoding.trim() {
        "" | "identity" => Some(body.as_ref().into()),
        "zstd" => {
            let mut plain = Vec::new();
            zstd::stream::read::Decoder::new(body.as_ref()).ok()?.take(MAX_BODY).read_to_end(&mut plain).ok()?;
            Some(plain.into())
        }
        _ => None,
    }
}

/// `/codex/…`: what a Codex with its own login asks OpenAI's provider.
pub(super) async fn codex(State(proxy): State<Arc<Proxy>>, method: Method, OriginalUri(uri): OriginalUri, headers: HeaderMap, body: Bytes) -> Response {
    let Some(path) = own_path(&uri, &proxy.cfg().server.api_key) else {
        let error = TachyonError { status: 401, message: "invalid proxy api key".into(), kind: Some(ErrorKind::ProxyKey), problem: None };
        return refuse(404, &i18n::error_message(&error));
    };
    let to = To::openai(&headers, path, uri.query());
    match (method.as_str(), path) {
        // It tries a WebSocket first; this answer makes it use plain requests for good.
        ("GET", "/responses") => StatusCode::UPGRADE_REQUIRED.into_response(),
        ("GET", "/models") => models(&proxy, to, headers).await,
        ("POST", "/responses") => {
            let Some(plain_body) = unpacked(&headers, &body) else {
                return onward::pass_on(&proxy, &method, to, &headers, body).await;
            };
            let Ok(mut request) = serde_json::from_slice::<Value>(&plain_body) else {
                return onward::pass_on(&proxy, &method, to, &headers, body.clone()).await;
            };
            if plain(&request["model"]).trim().to_lowercase().starts_with(MODEL_PREFIX) {
                return tachyons(proxy, &headers, &request).await;
            }
            if !request::without_our_items(&mut request) {
                return onward::pass_on(&proxy, &method, to, &headers, body.clone()).await;
            }
            let mut headers = headers;
            headers.remove(header::CONTENT_ENCODING);
            onward::pass_on(&proxy, &method, to, &headers, Bytes::from(request.to_string())).await
        }
        _ => onward::pass_on(&proxy, &method, to, &headers, body).await,
    }
}

/// The path after `/codex`, and after the key in it when the proxy has one (the address is the
/// only thing of OpenAI's provider that can be set: no header can carry the key).
fn own_path<'a>(uri: &'a Uri, api_key: &str) -> Option<&'a str> {
    let path = uri.path().strip_prefix("/codex")?;
    match codex_path_key(api_key) {
        Some(key) => path.strip_prefix('/')?.strip_prefix(key.as_str()).filter(|rest| rest.starts_with('/')),
        None => Some(path),
    }
}

/// OpenAI's models for this login with Tachyon's after them. An answer that is not a model list
/// goes back as it is: Codex uses the list it came with then.
async fn models(proxy: &Proxy, to: To, mut headers: HeaderMap) -> Response {
    headers.remove(header::ACCEPT_ENCODING); // read here
    let theirs = onward::pass_on(proxy, &Method::GET, to, &headers, Bytes::new()).await;
    if theirs.status() != StatusCode::OK {
        return theirs;
    }
    let (mut parts, body) = theirs.into_parts();
    let Ok(body) = axum::body::to_bytes(body, 64 * 1024 * 1024).await else {
        return refuse(502, "OpenAI's model list broke off");
    };
    let Ok(mut list) = serde_json::from_slice::<Value>(&body) else {
        return Response::from_parts(parts, body.into());
    };
    let Some(models) = list.get_mut("models").and_then(Value::as_array_mut) else {
        return Response::from_parts(parts, body.into());
    };
    let tachyon = proxy.tachyon();
    // No login here: the list is asked for whenever Codex starts.
    let ids: Vec<String> = tachyon.chat_model_ids_without_login().await.into_iter().filter(|m| catalog::usable(m)).collect();
    models.retain(|model| !str_of(&model["slug"]).starts_with(MODEL_PREFIX));
    models.extend(codex_models(&ids, &tachyon.model_details(), i18n::ui_language(), true));
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, list.to_string().into())
}

#[cfg(test)]
mod tests;
