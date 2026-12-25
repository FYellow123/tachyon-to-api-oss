use super::*;
use crate::problem::Problem;
use super::test_support::*;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use wiremock::ResponseTemplate;

#[tokio::test]
async fn expired_cookie_triggers_login_and_retry() {
    let server = server(|request| {
        if cookie_of(request) == "sid=old" {
            ResponseTemplate::new(401)
        } else {
            ResponseTemplate::new(200)
                .set_body_json(json!({"name": "me"}))
                .insert_header("set-cookie", "sid=rolled; Path=/")
        }
    })
    .await;
    let (client, logins) = client_for(&server.uri(), "sid=old", None);
    assert_eq!(client.me().await.unwrap(), json!({"name": "me"}));
    assert_eq!(cookies_seen(&server).await, ["sid=old", "sid=new"]);
    assert_eq!(logins.load(Ordering::SeqCst), 1);
    assert_eq!(client.cookie_header(), "sid=rolled");
}

#[tokio::test]
async fn routing_gets_models_without_logging_in() {
    let body = json!([
        {"aiServiceType": "CLAUDE_OPUS_5_5", "isAvailableForChat": true},
        {"aiServiceType": "EMBEDDING", "isAvailableForChat": false},
    ]);
    let server = server(move |request| match cookie_of(request) {
        "sid=ok" => ResponseTemplate::new(200).set_body_json(body.clone()),
        _ => ResponseTemplate::new(401),
    })
    .await;
    // No session: the built-in list, without a login.
    let (client, logins) = client_for(&server.uri(), "", None);
    let fallback: Vec<String> = crate::catalog::FALLBACK_CHAT_MODELS.iter().map(|s| s.to_string()).collect();
    assert_eq!(client.chat_model_ids_without_login().await, fallback);
    // An expired one: rejected, still no login.
    client.inner.cookies.lock().unwrap().replace("sid=expired");
    assert_eq!(client.chat_model_ids_without_login().await, fallback);
    assert_eq!(logins.load(Ordering::SeqCst), 0);
    // A working one: the real list, kept for later.
    client.inner.cookies.lock().unwrap().replace("sid=ok");
    assert_eq!(client.chat_model_ids_without_login().await, ["CLAUDE_OPUS_5_5"]);
    // Expired again and the list stale: the last list beats the built-in one.
    client.inner.cookies.lock().unwrap().replace("sid=expired");
    if let Some((_, at)) = client.inner.models.lock().unwrap().as_mut() {
        *at -= MODELS_TTL * 2;
    }
    assert_eq!(client.chat_model_ids_without_login().await, ["CLAUDE_OPUS_5_5"]);
    assert_eq!(logins.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn missing_cookie_logs_in_without_a_failing_request() {
    let server = server(|_| ResponseTemplate::new(200).set_body_json(json!({}))).await;
    let (client, _) = client_for(&server.uri(), "", None);
    client.me().await.unwrap();
    assert_eq!(cookies_seen(&server).await, ["sid=new"]);
}

#[tokio::test]
async fn after_logging_out_only_an_explicit_login_logs_in() {
    let server = server(|request| match cookie_of(request) {
        "sid=new" => ResponseTemplate::new(200).set_body_json(json!({})),
        _ => ResponseTemplate::new(401),
    })
    .await;
    let (client, logins) = client_for(&server.uri(), "sid=old", None);
    let ran = Arc::new(AtomicUsize::new(0));
    let counter = ran.clone();
    client.sign_out(async move { counter.store(1, Ordering::SeqCst) }).await;
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    assert_eq!(client.cookie_header(), "");

    let error = client.me().await.unwrap_err();
    assert_eq!((error.status, error.kind), (401, Some(ErrorKind::SignedOut)));
    assert_eq!(logins.load(Ordering::SeqCst), 0);
    assert!(cookies_seen(&server).await.is_empty(), "no request without a session");
    // A replaced client (new settings) stays logged out too.
    let settings = client.inner.settings.clone();
    assert!(client.reconfigured(settings, client.inner.auth.clone()).unwrap().is_signed_out());

    client.login_again().await.unwrap();
    assert!(!client.is_signed_out());
    client.me().await.unwrap();
    assert_eq!(logins.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn logging_in_after_logging_out_opens_the_window_directly() {
    struct WindowLogin(Arc<Mutex<Vec<&'static str>>>);
    impl Authenticator for WindowLogin {
        fn login(&self) -> LoginFuture {
            self.0.lock().unwrap().push("login");
            Box::pin(async { Ok("sid=new".to_string()) })
        }
        fn login_in_window(&self) -> LoginFuture {
            self.0.lock().unwrap().push("window");
            Box::pin(async { Ok("sid=new".to_string()) })
        }
    }
    let server = server(|_| ResponseTemplate::new(200).set_body_json(json!({}))).await;
    let (client, _) = client_for(&server.uri(), "sid=old", None);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let settings = client.inner.settings.clone();
    let client = client.reconfigured(settings, Arc::new(WindowLogin(calls.clone()))).unwrap();
    client.login_again().await.unwrap(); // logged in: silent first
    client.sign_out(async {}).await;
    client.login_again().await.unwrap();
    assert_eq!(*calls.lock().unwrap(), ["login", "window"]);
}

/// A login that goes as scripted, and says which way it was asked.
struct ScriptedLogin {
    calls: Arc<Mutex<Vec<&'static str>>>,
    result: Result<String, LoginError>,
}

impl ScriptedLogin {
    fn asked(&self, how: &'static str) -> LoginFuture {
        self.calls.lock().unwrap().push(how);
        let result = self.result.clone();
        Box::pin(async move { result })
    }
}

impl Authenticator for ScriptedLogin {
    fn login(&self) -> LoginFuture {
        self.asked("login")
    }
    fn login_in_window(&self) -> LoginFuture {
        self.asked("window")
    }
    fn login_silently(&self) -> LoginFuture {
        self.asked("silent")
    }
}

/// A client without a session whose logins end with `result`, and the ways they were asked.
fn client_with_login(base_url: &str, result: Result<String, LoginError>) -> (TachyonClient, Arc<Mutex<Vec<&'static str>>>) {
    let (client, _) = client_for(base_url, "", None);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let settings = client.inner.settings.clone();
    let login = ScriptedLogin { calls: calls.clone(), result };
    (client.reconfigured(settings, Arc::new(login)).unwrap(), calls)
}

#[tokio::test]
async fn closing_the_login_window_stops_the_logins() {
    let server = server(|_| ResponseTemplate::new(200).set_body_json(json!({}))).await;
    let (client, calls) = client_with_login(&server.uri(), Err(LoginError::Declined));
    for _ in 0..2 {
        let error = client.me().await.unwrap_err();
        assert_eq!((error.status, error.kind), (401, Some(ErrorKind::SignedOut)));
    }
    assert!(client.is_signed_out());
    assert_eq!(*calls.lock().unwrap(), ["login"], "the second request asks nobody");

    // The user's own login goes straight to the window; closing that one changes nothing.
    assert_eq!(client.login_again().await.unwrap_err().kind, Some(ErrorKind::SignedOut));
    assert!(client.is_signed_out());
    assert_eq!(*calls.lock().unwrap(), ["login", "window"]);
}

#[tokio::test]
async fn a_login_that_fails_otherwise_is_tried_again() {
    let server = server(|_| ResponseTemplate::new(200).set_body_json(json!({}))).await;
    let (client, calls) = client_with_login(&server.uri(), Err(LoginError::Failed(Problem::new("login.timeout").arg("seconds", 300))));
    for _ in 0..2 {
        let error = client.me().await.unwrap_err();
        assert_eq!((error.status, error.kind), (401, Some(ErrorKind::Auth)));
    }
    assert!(!client.is_signed_out());
    assert_eq!(*calls.lock().unwrap(), ["login", "login"]);
}

#[tokio::test]
async fn a_silent_login_that_fails_leaves_the_user_logged_out() {
    let server = server(|_| ResponseTemplate::new(200).set_body_json(json!({}))).await;
    let (client, calls) = client_with_login(&server.uri(), Err(LoginError::Failed(Problem::new("login.needs_input"))));
    assert_eq!(client.login_silently().await.unwrap_err().kind, Some(ErrorKind::SignedOut));
    assert!(client.is_signed_out());
    assert_eq!(client.me().await.unwrap_err().kind, Some(ErrorKind::SignedOut));
    assert_eq!(*calls.lock().unwrap(), ["silent"]);
    assert!(cookies_seen(&server).await.is_empty(), "no request without a session");

    let (client, calls) = client_with_login(&server.uri(), Ok("sid=new".into()));
    client.login_silently().await.unwrap();
    assert!(!client.is_signed_out());
    client.me().await.unwrap();
    assert_eq!(*calls.lock().unwrap(), ["silent"]);
    assert_eq!(cookies_seen(&server).await, ["sid=new"]);
}

#[tokio::test]
async fn redirect_to_login_counts_as_expired_and_gives_up_after_one_retry() {
    let server = server(|_| ResponseTemplate::new(307).insert_header("location", "/login")).await;
    let (client, logins) = client_for(&server.uri(), "sid=old", None);
    let error = client.me().await.unwrap_err();
    assert_eq!((error.status, error.kind), (401, Some(ErrorKind::Auth)));
    assert_eq!(logins.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn redirect_that_rolls_the_cookie_still_triggers_login() {
    // Seen on /api/chats (2026-10-30): 307 to /login while setting new session cookies. Comparing against
    // the cookie sent made refresh_login think another request had logged in already.
    let server = server(|request| {
        if cookie_of(request) == "sid=new" {
            ResponseTemplate::new(200).set_body_json(json!({"ok": true}))
        } else {
            ResponseTemplate::new(307)
                .insert_header("location", "/login")
                .insert_header("set-cookie", "sid=rolled; Path=/")
        }
    })
    .await;
    let (client, logins) = client_for(&server.uri(), "sid=old", None);
    assert_eq!(client.me().await.unwrap(), json!({"ok": true}));
    assert_eq!(cookies_seen(&server).await, ["sid=old", "sid=new"]);
    assert_eq!(logins.load(Ordering::SeqCst), 1);
}

fn closed_port_url() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    url
}

#[tokio::test]
async fn connect_failures_are_retried() {
    let server = server(|_| ResponseTemplate::new(200).set_body_json(json!({"ok": true}))).await;
    let (client, _) = client_for(&server.uri(), "sid=old", None);
    let (dead, live) = (closed_port_url(), server.uri());
    let attempts = AtomicUsize::new(0);
    let response = client
        .send_retrying(|| {
            let url = if attempts.fetch_add(1, Ordering::SeqCst) < 2 { &dead } else { &live };
            client.inner.http.get(url.as_str())
        })
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
}

/// The proxy's 407s fail at once: they are waited out for CONNECT_RETRY_FOR retry delays,
/// well past the CONNECT_RETRIES a slow failure gets.
#[tokio::test]
async fn a_stretch_of_proxy_407s_is_waited_out() {
    let server = server(|_| ResponseTemplate::new(200).set_body_json(json!({"ok": true}))).await;
    let delay = Duration::from_millis(10);
    let (client, _) = client_retrying(&server.uri(), "sid=old", None, delay);
    let (proxy, asked) = crate::testing::refusing_proxy(usize::MAX).await;
    let refused = crate::net::builder().proxy(reqwest::Proxy::all(&proxy).unwrap()).build().unwrap();
    let live = server.uri();

    // Six 407s (60 ms + ... of waiting), then the proxy lets the request through.
    let response = client
        .send_retrying(|| match asked.load(Ordering::SeqCst) {
            0..6 => refused.get("https://tachyon.invalid/"),
            _ => client.inner.http.get(live.as_str()),
        })
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(asked.load(Ordering::SeqCst), 6);

    // 407s that do not end: given up after 1+2+3+4+5+5... = 60 retry delays (15 tries).
    let started = Instant::now();
    let error = client.send_retrying(|| refused.get("https://tachyon.invalid/")).await.unwrap_err();
    assert_eq!((error.status, error.kind), (502, Some(ErrorKind::Unreachable)));
    assert!(error.message.contains("proxy authorization required"), "{}", error.message);
    assert!(started.elapsed() >= delay * CONNECT_RETRY_FOR, "{:?}", started.elapsed());
    let tries = asked.load(Ordering::SeqCst) - 6;
    assert!((8..=15).contains(&tries), "{tries}");
}

#[tokio::test]
async fn persistent_connect_failure_becomes_502() {
    let (client, _) = client_for(&closed_port_url(), "sid=old", None);
    let error = client.me().await.unwrap_err();
    assert_eq!((error.status, error.kind), (502, Some(ErrorKind::Unreachable)));
    assert!(error.message.starts_with("cannot reach Tachyon"), "{}", error.message);
}
