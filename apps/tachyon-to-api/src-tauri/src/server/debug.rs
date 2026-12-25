//! Debug builds only, and only when TACHYON_DEBUG_PASSTHROUGH is set: /debug/tachyon/<path> is
//! passed to Tachyon's workspace API with the app's own session, so experiments against the real
//! service (billing, the prompt cache, what a chat does in odd states) can be scripted without a
//! browser. Release builds do not have this route.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, RawQuery, State};
use axum::http::{header, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::Router;
use serde_json::Value;

use super::{tachyon_error_response, Proxy};

pub(super) const SWITCH: &str = "TACHYON_DEBUG_PASSTHROUGH";

pub(super) fn routes(router: Router<Arc<Proxy>>) -> Router<Arc<Proxy>> {
    if std::env::var_os(SWITCH).is_none() {
        return router;
    }
    log::warn!("{SWITCH} is set: /debug/tachyon/ passes requests to Tachyon with the app's session");
    router.route("/debug/tachyon/{*path}", any(passthrough))
}

async fn passthrough(
    State(proxy): State<Arc<Proxy>>,
    method: Method,
    Path(path): Path<String>,
    RawQuery(query): RawQuery,
    body: Bytes,
) -> Response {
    let body = serde_json::from_slice::<Value>(&body).ok();
    let path = match query {
        Some(query) => format!("/{path}?{query}"),
        None => format!("/{path}"),
    };
    match proxy.tachyon().workspace_raw(method, &path, body.as_ref()).await {
        Ok((status, text)) => {
            let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
            (status, [(header::CONTENT_TYPE, "application/json")], text).into_response()
        }
        Err(e) => tachyon_error_response(&e),
    }
}
