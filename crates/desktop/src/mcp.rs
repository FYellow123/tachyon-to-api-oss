//! /mcp, as both apps serve it, and what they ask of every request.

use app_shared::knowledge::protocol::{Command, Reply};
use app_shared::knowledge::remote::Remote;
use axum::body::Bytes;
use axum::extract::Request;
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;

/// A page in a browser can post to this computer's ports: what comes from a web page's origin is
/// refused, on every route. The clients (command line programs) send no Origin.
pub async fn refuse_web_pages(request: Request, next: Next) -> Response {
    if !local_origin(request.headers()) {
        return (StatusCode::FORBIDDEN, "requests from web pages are not accepted").into_response();
    }
    next.run(request).await
}

/// No Origin (a CLI client), or this computer.
fn local_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else { return true };
    let host = url::Url::parse(origin).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    ["127.0.0.1", "localhost", "[::1]", "::1"].contains(&host.as_str())
}

/// The company search's MCP server (crates/knowledge); None: the library could not be loaded.
pub async fn answer(library: Option<&Remote>, headers: &HeaderMap, body: Bytes) -> Response {
    let Some(library) = library else {
        return (StatusCode::SERVICE_UNAVAILABLE, "the company search could not be loaded").into_response();
    };
    let user_agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let Ok(body) = String::from_utf8(body.into()) else {
        return (StatusCode::BAD_REQUEST, "the request is not UTF-8").into_response();
    };
    match library.command::<Reply>(&Command::Mcp { user_agent, body }).await {
        Ok(reply) => {
            let status = StatusCode::from_u16(reply.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            reply.body.map_or_else(|| status.into_response(), |body| (status, Json(body)).into_response())
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// /mcp has no stream of server messages: GET is not offered.
pub async fn no_stream() -> Response {
    (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST")], "").into_response()
}
