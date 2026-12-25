//! Shared by the Tachyon client tests: a client with a fake login, and a fake server.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use wiremock::matchers::any;
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use super::{Authenticator, LoginFuture, Settings, TachyonClient};

struct FakeLogin {
    calls: Arc<AtomicUsize>,
}

impl Authenticator for FakeLogin {
    fn login(&self) -> LoginFuture {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok("sid=new".to_string()) })
    }
}

pub(super) fn client_for(base_url: &str, cookie: &str, pool_file: Option<PathBuf>) -> (TachyonClient, Arc<AtomicUsize>) {
    client_retrying(base_url, cookie, pool_file, Duration::ZERO)
}

/// client_for with a retry delay (none there: a retry follows at once).
pub(super) fn client_retrying(
    base_url: &str,
    cookie: &str,
    pool_file: Option<PathBuf>,
    retry_delay: Duration,
) -> (TachyonClient, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let settings = Settings {
        base_url: base_url.into(),
        workspace: "ws".into(),
        timeout: Duration::from_secs(10),
        session_pool: 0,
        pool_file,
        section: String::new(),
        section_file: None,
    };
    let client = TachyonClient::with_http(settings, Arc::new(FakeLogin { calls: calls.clone() }), super::test_clients(), retry_delay);
    client.inner.cookies.lock().unwrap().replace(cookie);
    (client, calls)
}

pub(super) async fn server(respond: impl Fn(&Request) -> ResponseTemplate + Send + Sync + 'static) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(any()).respond_with(respond).mount(&server).await;
    server
}

pub(super) async fn cookies_seen(server: &MockServer) -> Vec<String> {
    let requests = server.received_requests().await.unwrap();
    requests
        .iter()
        .map(|r| r.headers.get("cookie").map(|v| v.to_str().unwrap().to_string()).unwrap_or_default())
        .collect()
}

pub(super) fn cookie_of(request: &Request) -> &str {
    request.headers.get("cookie").and_then(|v| v.to_str().ok()).unwrap_or("")
}
