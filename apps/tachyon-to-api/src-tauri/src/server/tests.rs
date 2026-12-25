use super::*;
use super::test_support::*;
use std::time::Duration;
use crate::requests::{prune_dumps, State as RequestState};
use crate::testing::{output, status, temp_dir, FakeTachyon};
use wiremock::ResponseTemplate;

#[test]
fn error_response_keeps_status_and_type() {
    let response = tachyon_error_response(&TachyonError::new(429, "slow down"));
    assert_eq!(response.status(), 429);
    let response = error_response(200, "odd");
    assert_eq!(response.status(), 502);
    assert_eq!(error_type(429), "rate_limit_error");
}

#[tokio::test]
async fn busy_ports_are_skipped_and_other_proxies_recognised() {
    let fake = FakeTachyon::start().await;
    let first = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = first.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(first, router(proxy_for(&fake))).await.unwrap() });
    let bound = bind("127.0.0.1", port).await.unwrap();
    assert_ne!(bound.port, port);
    assert_eq!(bound.other_proxy, Some(port));
    assert!(!is_tachyon_proxy("127.0.0.1", bound.port).await); // listening, but not serving yet
}

#[tokio::test]
async fn addresses_are_checked_before_they_are_saved() {
    let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let free_port = free.local_addr().unwrap().port();
    drop(free);
    assert_eq!(check_address("127.0.0.1", free_port, None).await, AddressCheck::Free);

    let fake = FakeTachyon::start().await;
    let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_port = proxy.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(proxy, router(proxy_for(&fake))).await.unwrap() });
    assert_eq!(check_address("127.0.0.1", proxy_port, None).await, AddressCheck::OtherProxy);
    // The proxy's own port: moving there is fine.
    assert_eq!(check_address("127.0.0.1", proxy_port, Some(proxy_port)).await, AddressCheck::Free);

    let other = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let other_port = other.local_addr().unwrap().port();
    assert_eq!(check_address("127.0.0.1", other_port, None).await, AddressCheck::Taken);

    // A system port: refused without touching it (see FIRST_USER_PORT).
    assert!(matches!(check_address("127.0.0.1", 135, None).await, AddressCheck::Failed { .. }));
    assert!(!is_tachyon_proxy("127.0.0.1", 135).await);

    // TEST-NET-3: never an address of this computer.
    assert!(matches!(check_address("203.0.113.7", free_port, None).await, AddressCheck::NotHere { .. }));
}

#[test]
fn old_dumps_are_pruned() {
    let dir = temp_dir("dumps");
    std::fs::write(dir.join("a.txt"), "x").unwrap();
    assert_eq!(prune_dumps(&dir, Duration::from_secs(3600)), 0);
    assert_eq!(prune_dumps(&dir, Duration::ZERO), 1);
    assert_eq!(prune_dumps(&dir.join("missing"), Duration::ZERO), 0);
}

async fn serve(proxy: Arc<Proxy>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router(proxy)).await.unwrap() });
    url
}

fn http() -> reqwest::Client {
    crate::net::builder().no_proxy().build().unwrap()
}

#[tokio::test]
async fn messages_over_http_stream_and_non_stream() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output("Hel"), output("lo")], vec![output("Hi")]]);
    let proxy = proxy_for(&fake);
    let url = serve(proxy.clone()).await;
    let body = json!({"model": "claude-haiku-5-5", "max_tokens": 10, "messages": [{"role": "user", "content": "hi"}]});

    let response = http().post(format!("{url}/v1/messages")).json(&body).send().await.unwrap();
    assert_eq!(response.status(), 200);
    let message: Value = response.json().await.unwrap();
    assert_eq!(message["content"], json!([{"type": "text", "text": "Hello"}]));
    assert_eq!(fake.state().payloads()[0]["modelName"], "CLAUDE_HAIKU_5_5");

    let mut streaming = body.clone();
    streaming["stream"] = json!(true);
    let response = http().post(format!("{url}/v1/messages")).json(&streaming).send().await.unwrap();
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    let text = response.text().await.unwrap();
    assert!(text.starts_with("event: message_start\ndata: "));
    assert!(text.contains("\"text\":\"Hi\""));
    assert!(text.trim_end().ends_with("event: message_stop\ndata: {\"type\":\"message_stop\"}"));
    for _ in 0..100 {
        if proxy.in_flight() == 0 {
            break; // the server drops the body right after sending its end
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(proxy.in_flight(), 0);

    let bad = http().post(format!("{url}/v1/messages")).body("{").send().await.unwrap();
    assert_eq!(bad.status(), 400);
    let models: Value = http().get(format!("{url}/v1/models")).send().await.unwrap().json().await.unwrap();
    assert_eq!(models["first_id"], "CLAUDE_OPUS_5_5");
    let ping: Value = http().get(format!("{url}/ping")).send().await.unwrap().json().await.unwrap();
    assert_eq!(ping["service"], SERVICE);
    let count: Value = http().post(format!("{url}/v1/messages/count_tokens")).json(&body).send().await.unwrap().json().await.unwrap();
    assert!(count["input_tokens"].as_u64().unwrap() > 100);
}

#[tokio::test]
async fn a_request_the_client_gives_up_before_its_answer_ends_as_disconnected() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output("partial"), status("PROCESSING")]]); // the reply never ends
    let proxy = proxy_for(&fake);
    let states = Arc::new(Mutex::new(Vec::new()));
    let sink = states.clone();
    proxy.observe(Arc::new(move |record: &Record| sink.lock().unwrap().push(record.state)));
    let url = serve(proxy.clone()).await;
    // Not streamed: the whole request is spent waiting, with no response body to drop.
    let body = json!({"model": "claude-haiku-5-5", "messages": [{"role": "user", "content": "hi"}]});
    let gone = http().post(format!("{url}/v1/messages")).timeout(Duration::from_millis(500)).json(&body).send().await;
    assert!(gone.is_err());
    for _ in 0..300 {
        if proxy.in_flight() == 0 && states.lock().unwrap().last() != Some(&RequestState::Running) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(states.lock().unwrap().last(), Some(&RequestState::Disconnected));
    assert_eq!(proxy.in_flight(), 0);
}

#[tokio::test]
async fn web_pages_are_refused_on_every_route() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output("Hi")]]);
    let url = serve(proxy_for(&fake)).await;
    let body = json!({"model": "claude-haiku-5-5", "messages": [{"role": "user", "content": "hi"}]});
    let from = |origin: &'static str| http().post(format!("{url}/v1/messages")).header("Origin", origin).json(&body).send();
    // A page somewhere posting to this computer: nothing is sent to Tachyon for it.
    assert_eq!(from("https://evil.example").await.unwrap().status(), 403);
    assert!(fake.state().payloads().is_empty());
    assert_eq!(http().get(format!("{url}/ping")).header("Origin", "https://evil.example").send().await.unwrap().status(), 403);
    // A page served from this computer (a local tool) is the user's own.
    assert_eq!(from("http://localhost:3000").await.unwrap().status(), 200);
}

#[tokio::test]
async fn errors_over_http_follow_the_ui_language() {
    let fake = FakeTachyon::start().await;
    fake.on_chat(|_, _, _| ResponseTemplate::new(429).set_body_string(r#"{"message": "slow down"}"#).into());
    let url = serve(proxy_for(&fake)).await;
    // Not the language of the question: the app does not look at it.
    let body = json!({"model": "x", "messages": [{"role": "user", "content": "帮我看一下这个文件"}]});
    let response = http().post(format!("{url}/v1/messages")).json(&body).send().await.unwrap();
    assert_eq!(response.status(), 429);
    let error: Value = response.json().await.unwrap();
    assert_eq!(error["error"]["type"], "rate_limit_error");
    assert_eq!(error["error"]["message"], i18n::error_message(&TachyonError::new(429, "slow down")));
}

#[tokio::test]
async fn prompts_past_the_capacity_get_anthropics_too_long_error() {
    let fake = FakeTachyon::start().await;
    let url = serve(proxy_for(&fake)).await;
    let capacity = crate::catalog::capacity_bytes("GPT_6_LUNA");
    let text = format!("帮我看一下{}", "x".repeat(capacity));
    let body = json!({"model": "GPT_6_LUNA", "messages": [{"role": "user", "content": text}]});
    let response = http().post(format!("{url}/v1/messages")).json(&body).send().await.unwrap();
    assert_eq!(response.status(), 400);
    let error: Value = response.json().await.unwrap();
    assert_eq!(error["error"]["type"], "invalid_request_error");
    let message = error["error"]["message"].as_str().unwrap();
    // Claude Code matches ^prompt is too long: \d+ tokens > \d+ maximum$ (not localized).
    let tail = format!(" tokens > {} maximum", capacity / 4);
    assert!(message.starts_with("prompt is too long: ") && message.ends_with(&tail), "{message}");
    assert!(fake.state().payloads().is_empty()); // never sent to Tachyon
}

#[tokio::test]
async fn api_key_is_checked_when_set() {
    let fake = FakeTachyon::start().await;
    let mut cfg = Config::default();
    cfg.server.api_key = "secret".into();
    let proxy = Proxy::new(fake.client(), AttachmentStore::new(None), Arc::new(cfg), None, None, None);
    let url = serve(proxy).await;
    let models = |auth: Option<(&'static str, &'static str)>| {
        let mut request = http().get(format!("{url}/v1/models"));
        if let Some((name, value)) = auth {
            request = request.header(name, value);
        }
        async move { request.send().await.unwrap().status().as_u16() }
    };
    assert_eq!(models(None).await, 401);
    assert_eq!(models(Some(("x-api-key", "wrong"))).await, 401);
    assert_eq!(models(Some(("x-api-key", "secret"))).await, 200);
    assert_eq!(models(Some(("authorization", "Bearer secret"))).await, 200);
    assert_eq!(http().get(format!("{url}/ping")).send().await.unwrap().status(), 200); // not under /v1
}

#[tokio::test]
async fn debug_dumps_are_written_when_enabled() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output("dumped")]]);
    let dir = temp_dir("dump-on");
    let mut cfg = Config::default();
    cfg.debug.enabled = true;
    let proxy = Proxy::new(fake.client(), AttachmentStore::new(None), Arc::new(cfg), Some(dir.clone()), None, None);
    let url = serve(proxy).await;
    let body = json!({"model": "x", "messages": [{"role": "user", "content": "hi"}]});
    http().post(format!("{url}/v1/messages")).json(&body).send().await.unwrap();
    let names: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.iter().any(|n| n.ends_with("_prompt.txt")) && names.iter().any(|n| n.ends_with("_output.txt")));
}

#[tokio::test]
async fn web_pages_and_wrong_keys_are_refused() {
    let mut cfg = Config::default();
    cfg.server.api_key = "k".into();
    let fake = FakeTachyon::start().await;
    let proxy = proxy_for(&fake);
    proxy.set_cfg(Arc::new(cfg));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router(proxy)).await.unwrap() });
    let http = || crate::net::builder().no_proxy().build().unwrap();
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
    let from_page = http().post(&url).header("Origin", "https://evil.example").header("Authorization", "Bearer k").json(&ping).send().await.unwrap();
    assert_eq!(from_page.status(), 403);
    let no_key = http().post(&url).json(&ping).send().await.unwrap();
    assert_eq!(no_key.status(), 401);
    // Behind them is the library's MCP server, which the tests go without (crates/knowledge/tests).
    let ok = http().post(&url).header("Origin", "http://127.0.0.1:8787").header("Authorization", "Bearer k").json(&ping).send().await.unwrap();
    assert_eq!(ok.status(), 503);
    // It has no stream to offer.
    let stream = http().get(&url).header("Authorization", "Bearer k").send().await.unwrap();
    assert_eq!(stream.status(), 405);
}
