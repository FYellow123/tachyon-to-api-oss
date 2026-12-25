//! The port: the MCP server (the knowledge library answers), and what Tachyon to API asks of this
//! app (app_shared::running).

use std::sync::Arc;

use app_desktop::mcp::{answer, no_stream, refuse_web_pages};
use app_shared::knowledge::remote::Remote;
use app_shared::running::KNOWLEDGE;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

/// What the routes need of the app.
#[derive(Clone)]
pub struct Shared {
    pub library: Option<Arc<Remote>>,
    /// The API key in force (empty: none is asked for).
    pub key: Arc<dyn Fn() -> String + Send + Sync>,
    pub quit: Arc<dyn Fn() + Send + Sync>,
}

pub fn router(shared: Shared) -> Router {
    Router::new()
        .route("/mcp", post(mcp).get(no_stream))
        .route("/quit", post(quit))
        .layer(middleware::from_fn_with_state(shared.clone(), check_key))
        .route("/ping", get(ping))
        .layer(DefaultBodyLimit::disable())
        .layer(middleware::from_fn(refuse_web_pages))
        .with_state(shared)
}

async fn check_key(State(shared): State<Shared>, request: Request, next: Next) -> Response {
    if !has_key(request.headers(), &(shared.key)()) {
        return (StatusCode::UNAUTHORIZED, "invalid api key").into_response();
    }
    next.run(request).await
}

fn has_key(headers: &HeaderMap, key: &str) -> bool {
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let bearer = text("authorization");
    let supplied = match text("x-api-key") {
        "" => bearer.strip_prefix("Bearer ").unwrap_or(bearer).trim(),
        key => key,
    };
    key.is_empty() || supplied == key
}

async fn mcp(State(shared): State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    answer(shared.library.as_deref(), &headers, body).await
}

/// Tachyon to API was started: it has the search in it, this app leaves.
async fn quit(State(shared): State<Shared>) -> StatusCode {
    log::info!("Tachyon to API was started: it goes on with the company search");
    (shared.quit)();
    StatusCode::OK
}

async fn ping() -> Json<Value> {
    Json(json!({"service": KNOWLEDGE, "app": KNOWLEDGE}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn the_key_and_web_pages() {
        let quits = Arc::new(AtomicUsize::new(0));
        let counter = quits.clone();
        let quit = move || {
            counter.fetch_add(1, Ordering::SeqCst);
        };
        let shared = Shared { library: None, key: Arc::new(|| "k".into()), quit: Arc::new(quit) };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router(shared)).await.unwrap() });
        let http = app_shared::net::builder().no_proxy().build().unwrap();

        let ping: Value = http.get(format!("{url}/ping")).send().await.unwrap().json().await.unwrap();
        assert_eq!(ping["app"], "knowledge-mcp"); // asked without a key
        let status = async |request: reqwest::RequestBuilder| request.send().await.unwrap().status().as_u16();
        assert_eq!(status(http.post(format!("{url}/mcp")).body("{}")).await, 401);
        assert_eq!(status(http.post(format!("{url}/mcp")).header("authorization", "Bearer k").body("{}")).await, 503); // no library here
        assert_eq!(status(http.get(format!("{url}/mcp")).header("x-api-key", "k")).await, 405);
        assert_eq!(status(http.post(format!("{url}/quit"))).await, 401);
        assert_eq!(status(http.post(format!("{url}/quit")).header("x-api-key", "k").header("origin", "https://evil.example")).await, 403);
        assert_eq!(quits.load(Ordering::SeqCst), 0);
        assert_eq!(status(http.post(format!("{url}/quit")).header("x-api-key", "k")).await, 200);
        assert_eq!(quits.load(Ordering::SeqCst), 1);
    }
}
