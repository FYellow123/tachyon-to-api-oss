//! The HTTP routes: /v1/messages (with count_tokens and models), Codex's (responses.rs), /mcp,
//! /ping and /health, and the proxy API key check in front of them.

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, OriginalUri, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use app_desktop::mcp::{no_stream, refuse_web_pages};

use super::plan::make_plan;
use super::responses::{self, Shape};
use super::sse::{collect, sse, Unfinished};
use super::translate::translate;
use super::upstream::open_upstream;
use super::{error_response, onward, plain, request_id, tachyon_error_response, InFlight, Proxy, INTERRUPTED, SERVICE};
use crate::i18n;
use crate::prompt::{build_prompt, estimate_tokens};
use crate::requests::{Record, State as RequestState, Track};
use crate::routing::ROUTE_HEADER;
use crate::tachyon::{ErrorKind, EventStream, TachyonError};

pub fn router(proxy: Arc<Proxy>) -> Router {
    let v1 = Router::new()
        .route("/messages", post(messages))
        .route("/messages/count_tokens", post(count_tokens))
        .route("/models", get(list_models))
        .route("/responses", post(responses::create))
        .layer(middleware::from_fn_with_state(proxy.clone(), check_api_key));
    let mcp = Router::new()
        .route("/mcp", post(mcp).get(no_stream))
        .route("/show", post(show))
        .layer(middleware::from_fn_with_state(proxy.clone(), check_api_key));
    let routes = Router::new().nest("/v1", v1).merge(mcp).route("/codex/{*path}", any(responses::codex)).route("/ping", get(ping)).route("/health", get(health)).fallback(elsewhere);
    #[cfg(debug_assertions)]
    let routes = super::debug::routes(routes);
    routes
        .layer(DefaultBodyLimit::disable()) // images and long histories easily exceed 2 MB
        .layer(middleware::from_fn(refuse_web_pages))
        .with_state(proxy)
}

async fn mcp(State(proxy): State<Arc<Proxy>>, headers: HeaderMap, body: Bytes) -> Response {
    app_desktop::mcp::answer(proxy.knowledge.as_deref(), &headers, body).await
}

/// Knowledge MCP was started while this app runs, which has the company search in it: this one
/// comes to the front instead (app_shared::running).
async fn show(State(proxy): State<Arc<Proxy>>) -> StatusCode {
    if let Some(show) = proxy.on_show.get() {
        show();
    }
    StatusCode::OK
}

async fn check_api_key(State(proxy): State<Arc<Proxy>>, request: Request, next: Next) -> Response {
    match wrong_key(&proxy, request.headers()) {
        Some(refusal) => refusal,
        None => next.run(request).await,
    }
}

/// The refusal for a request without the proxy's API key, when one is set. A Claude Code that
/// keeps its own login has its own credential where the key would be, and sends the key in the
/// route header.
fn wrong_key(proxy: &Proxy, headers: &HeaderMap) -> Option<Response> {
    let cfg = proxy.cfg();
    let key = &cfg.server.api_key;
    if key.is_empty() {
        return None;
    }
    let text = |name| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let supplied = match (text(ROUTE_HEADER), text("x-api-key")) {
        ("", "") => text("authorization").strip_prefix("Bearer ").unwrap_or(text("authorization")).trim(),
        ("", key) => key,
        (key, _) => key.trim(),
    };
    if supplied == key {
        return None;
    }
    let error = TachyonError { status: 401, message: "invalid proxy api key".into(), kind: Some(ErrorKind::ProxyKey), problem: None };
    Some(tachyon_error_response(&error))
}

/// A path the proxy does not have: Anthropic's, for a Claude Code that keeps its own login
/// (onward.rs).
async fn elsewhere(State(proxy): State<Arc<Proxy>>, method: Method, OriginalUri(uri): OriginalUri, headers: HeaderMap, body: Bytes) -> Response {
    if !onward::own_credential(&proxy, &headers) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match wrong_key(&proxy, &headers) {
        Some(refusal) => refusal,
        None => onward::pass_on_path(&proxy, &method, &uri, &headers, body).await,
    }
}

async fn messages(State(proxy): State<Arc<Proxy>>, method: Method, OriginalUri(uri): OriginalUri, headers: HeaderMap, body: Bytes) -> Response {
    if let Some(response) = onward::take(&proxy, &method, &uri, &headers, &body).await {
        return response;
    }
    let Ok(body) = serde_json::from_slice::<Value>(&body) else {
        return error_response(400, "request body is not valid JSON");
    };
    answer(proxy, &headers, body, Dialect::Messages).await
}

/// The API a request came by, and its answer goes back by. The request itself is a Messages one
/// by now (see responses.rs).
pub(super) enum Dialect {
    Messages,
    Responses(Shape),
}

/// What of a Dialect the answer's errors and pings need.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tongue {
    Messages,
    Responses,
}

impl Dialect {
    fn tongue(&self) -> Tongue {
        match self {
            Dialect::Messages => Tongue::Messages,
            Dialect::Responses(_) => Tongue::Responses,
        }
    }

    fn events(self, events: EventStream) -> EventStream {
        match self {
            Dialect::Messages => events,
            Dialect::Responses(shape) => shape.events(events),
        }
    }
}

impl Tongue {
    fn refusal(self, e: &TachyonError) -> Response {
        match self {
            Tongue::Messages => tachyon_error_response(e),
            Tongue::Responses => {
                let (status, body) = responses::failure(e.status, &i18n::error_message(e), e.kind == Some(ErrorKind::TooLong));
                (StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), Json(body)).into_response()
            }
        }
    }
}

/// Answer a request with a reply of Tachyon's.
pub(super) async fn answer(proxy: Arc<Proxy>, headers: &HeaderMap, body: Value, dialect: Dialect) -> Response {
    let tongue = dialect.tongue();
    let in_flight = InFlight::new(&proxy);
    let force = proxy.force.clone();
    let user_agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let stream = body["stream"].as_bool().unwrap_or(false);
    let track = proxy.track(Record::new(&request_id(), user_agent, &plain(&body["model"]), stream));
    // The client may go away before there is a response (while the prompt is planned, files are
    // uploaded, or a reply that is not streamed is collected): this future is dropped then, and
    // the record must not stay "running".
    let mut pending = Unfinished::new(track.clone());
    let response = tokio::select! {
        response = respond(proxy, body, dialect, in_flight, track.clone()) => response,
        () = force.cancelled() => {
            track.finish(RequestState::Interrupted, |_| {});
            tongue.refusal(&TachyonError::new(503, INTERRUPTED))
        }
    };
    pending.done(); // answered, or the stream's own guard has it now
    response
}

async fn respond(proxy: Arc<Proxy>, body: Value, dialect: Dialect, in_flight: InFlight, track: Track) -> Response {
    let tongue = dialect.tongue();
    let started = async {
        let (plan, first) = make_plan(&proxy, &body, track.clone()).await?;
        let plan = Arc::new(plan);
        let upstream = open_upstream(proxy.clone(), plan.clone(), first).await?;
        Ok::<_, TachyonError>((plan, upstream))
    };
    let (plan, upstream) = match started.await {
        Ok(started) => started,
        Err(e) => {
            log::warn!("tachyon error {}: {}", e.status, e.message);
            track.fail(&e);
            return tongue.refusal(&e);
        }
    };
    let events = dialect.events(translate(upstream, plan, Some(proxy.clone())));
    if body["stream"].as_bool().unwrap_or(false) {
        let body = sse(events, tongue, track, proxy.force.clone(), in_flight);
        return Response::builder()
            .header(header::CONTENT_TYPE, "text/event-stream")
            .header(header::CACHE_CONTROL, "no-cache")
            .body(Body::from_stream(body))
            .expect("valid response");
    }
    let whole = match tongue {
        Tongue::Messages => collect(events).await,
        Tongue::Responses => responses::collect(events).await,
    };
    match whole {
        Ok(message) => Json(message).into_response(),
        Err(e) => {
            track.fail(&e);
            tongue.refusal(&e)
        }
    }
}

async fn count_tokens(State(proxy): State<Arc<Proxy>>, method: Method, OriginalUri(uri): OriginalUri, headers: HeaderMap, body: Bytes) -> Response {
    if let Some(response) = onward::take(&proxy, &method, &uri, &headers, &body).await {
        return response;
    }
    match serde_json::from_slice::<Value>(&body) {
        Ok(body) => Json(json!({"input_tokens": estimate_tokens(&build_prompt(&body).rendered.text)})).into_response(),
        Err(_) => error_response(400, "request body is not valid JSON"),
    }
}

async fn list_models(State(proxy): State<Arc<Proxy>>) -> Json<Value> {
    let ids = proxy.tachyon().chat_model_ids().await;
    let data: Vec<Value> = ids
        .iter()
        .map(|m| json!({"type": "model", "id": m, "display_name": m, "created_at": "2026-01-01T00:00:00Z"}))
        .collect();
    Json(json!({"data": data, "has_more": false, "first_id": ids.first(), "last_id": ids.last()}))
}

async fn ping() -> Json<Value> {
    Json(json!({"service": SERVICE, "app": app_shared::running::TACHYON}))
}

async fn health(State(proxy): State<Arc<Proxy>>) -> Response {
    match proxy.tachyon().me().await {
        Ok(_) => Json(json!({"status": "ok", "tachyon": "authenticated"})).into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"status": "error", "tachyon": e.message}))).into_response(),
    }
}
