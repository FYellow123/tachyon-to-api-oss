//! The HTTP routes: /v1/messages (with count_tokens and models), /mcp, /ping and /health, and
//! the proxy API key check in front of them.

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use super::plan::make_plan;
use super::sse::{collect, sse, Unfinished};
use super::translate::translate;
use super::upstream::open_upstream;
use super::{error_response, mcp, plain, request_id, tachyon_error_response, InFlight, Proxy, INTERRUPTED, SERVICE};
use crate::prompt::{build_prompt, estimate_tokens};
use crate::requests::{Record, State as RequestState, Track};
use crate::tachyon::{ErrorKind, TachyonError};

pub fn router(proxy: Arc<Proxy>) -> Router {
    let v1 = Router::new()
        .route("/messages", post(messages))
        .route("/messages/count_tokens", post(count_tokens))
        .route("/models", get(list_models))
        .layer(middleware::from_fn_with_state(proxy.clone(), check_api_key));
    let mcp = Router::new()
        .route("/mcp", post(mcp::post).get(mcp::get))
        .layer(middleware::from_fn_with_state(proxy.clone(), check_api_key));
    let routes = Router::new().nest("/v1", v1).merge(mcp).route("/ping", get(ping)).route("/health", get(health));
    #[cfg(debug_assertions)]
    let routes = super::debug::routes(routes);
    routes
        .layer(DefaultBodyLimit::disable()) // images and long histories easily exceed 2 MB
        .layer(middleware::from_fn(refuse_web_pages))
        .with_state(proxy)
}

/// A page in a browser can post to this computer's ports, and /v1/messages spends the user's
/// credits and reads the files a prompt names: what comes from a web page's origin is refused, on
/// every route. The clients (command line programs) send no Origin.
async fn refuse_web_pages(request: Request, next: Next) -> Response {
    if !mcp::local_origin(request.headers()) {
        return (StatusCode::FORBIDDEN, "requests from web pages are not accepted").into_response();
    }
    next.run(request).await
}

async fn check_api_key(State(proxy): State<Arc<Proxy>>, request: Request, next: Next) -> Response {
    let cfg = proxy.cfg();
    let key = &cfg.server.api_key;
    if key.is_empty() {
        return next.run(request).await;
    }
    let headers = request.headers();
    let text = |name| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let supplied = match text("x-api-key") {
        "" => text("authorization").strip_prefix("Bearer ").unwrap_or(text("authorization")).trim(),
        key => key,
    };
    if supplied != key {
        let error = TachyonError { status: 401, message: "invalid proxy api key".into(), kind: Some(ErrorKind::ProxyKey), problem: None };
        return tachyon_error_response(&error);
    }
    next.run(request).await
}

async fn messages(State(proxy): State<Arc<Proxy>>, headers: HeaderMap, body: Bytes) -> Response {
    let Ok(body) = serde_json::from_slice::<Value>(&body) else {
        return error_response(400, "request body is not valid JSON");
    };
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
        response = respond(proxy, body, in_flight, track.clone()) => response,
        () = force.cancelled() => {
            track.finish(RequestState::Interrupted, |_| {});
            error_response(503, INTERRUPTED)
        }
    };
    pending.done(); // answered, or the stream's own guard has it now
    response
}

async fn respond(proxy: Arc<Proxy>, body: Value, in_flight: InFlight, track: Track) -> Response {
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
            return tachyon_error_response(&e);
        }
    };
    let events = translate(upstream, plan, Some(proxy.clone()));
    if body["stream"].as_bool().unwrap_or(false) {
        let body = sse(events, track, proxy.force.clone(), in_flight);
        return Response::builder()
            .header(header::CONTENT_TYPE, "text/event-stream")
            .header(header::CACHE_CONTROL, "no-cache")
            .body(Body::from_stream(body))
            .expect("valid response");
    }
    match collect(events).await {
        Ok(message) => Json(message).into_response(),
        Err(e) => {
            track.fail(&e);
            tachyon_error_response(&e)
        }
    }
}

async fn count_tokens(body: Bytes) -> Response {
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
    Json(json!({"service": SERVICE, "app": "tachyon-to-api"}))
}

async fn health(State(proxy): State<Arc<Proxy>>) -> Response {
    match proxy.tachyon().me().await {
        Ok(_) => Json(json!({"status": "ok", "tachyon": "authenticated"})).into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"status": "error", "tachyon": e.message}))).into_response(),
    }
}
