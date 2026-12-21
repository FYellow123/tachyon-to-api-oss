use super::*;
use crate::config::Config;
use crate::server::router;
use crate::server::test_support::proxy_for;
use crate::testing::FakeTachyon;

async fn serve(cfg: Config) -> String {
    serve_proxy(cfg).await.0
}

async fn serve_proxy(cfg: Config) -> (String, Arc<Proxy>) {
    let fake = FakeTachyon::start().await;
    let proxy = proxy_for(&fake);
    proxy.set_cfg(Arc::new(cfg));
    (serve_this(fake, proxy.clone()).await, proxy)
}

async fn serve_this(fake: FakeTachyon, proxy: Arc<Proxy>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let served = proxy.clone();
    tokio::spawn(async move {
        let _fake = fake; // alive as long as the server
        axum::serve(listener, router(served)).await.unwrap()
    });
    url
}

fn http() -> reqwest::Client {
    crate::net::builder().no_proxy().build().unwrap()
}

async fn rpc(url: &str, message: Value) -> Value {
    let response = http().post(url).header("Accept", "application/json, text/event-stream").json(&message).send().await.unwrap();
    assert_eq!(response.status(), 200);
    response.json().await.unwrap()
}

#[tokio::test]
async fn the_handshake_and_tool_list() {
    let url = serve(Config::default()).await;
    let init = rpc(&url, json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}})).await;
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(init["result"]["serverInfo"]["name"], SERVER_NAME);
    let unknown = rpc(&url, json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {"protocolVersion": "1999-01-01"}})).await;
    assert_eq!(unknown["result"]["protocolVersion"], "2025-06-18");

    let note = http().post(&url).json(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).send().await.unwrap();
    assert_eq!(note.status(), 202);

    let list = rpc(&url, json!({"jsonrpc": "2.0", "id": "a", "method": "tools/list"})).await;
    let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["search", "read"]);
    assert_eq!(list["id"], "a");

    let missing = rpc(&url, json!({"jsonrpc": "2.0", "id": 3, "method": "resources/list"})).await;
    assert_eq!(missing["error"]["code"], -32601);
    assert_eq!(http().get(&url).send().await.unwrap().status(), 405);
}

#[tokio::test]
async fn tool_calls_answer_in_text_and_errors_are_flagged() {
    let url = serve(Config::default()).await; // nothing connected
    let call = |name: &str, arguments: Value| json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
    let found = rpc(&url, call("search", json!({"query": "決済"}))).await;
    let text = found["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("## Confluence\nNot connected"), "{text}");
    assert!(text.contains("## File server \\\\fileserver\nThe search failed"), "{text}"); // never checked: no share known
    assert_eq!(found["result"]["isError"], false);

    let empty = rpc(&url, call("search", json!({}))).await;
    assert_eq!(empty["result"]["isError"], true);
    let read = rpc(&url, call("read", json!({"id": "jira:ABC-1"}))).await;
    assert_eq!(read["result"]["isError"], true);
    assert!(read["result"]["content"][0]["text"].as_str().unwrap().contains("not connected"));
    let path = rpc(&url, call("read", json!({"id": "\\\\fileserver\\share\\a.txt"}))).await;
    assert!(path["result"]["content"][0]["text"].as_str().unwrap().contains("cannot be reached now"));
    let unknown = rpc(&url, call("delete", json!({}))).await;
    assert_eq!(unknown["error"]["code"], -32602);

    // Batches get a batch back.
    let batch = http().post(&url).json(&json!([{"jsonrpc": "2.0", "id": 1, "method": "ping"}])).send().await.unwrap();
    let answers: Value = batch.json().await.unwrap();
    assert_eq!(answers, json!([{"jsonrpc": "2.0", "id": 1, "result": {}}]));
}

#[tokio::test]
async fn calls_are_reported_with_the_client_and_system() {
    let mut cfg = Config::default();
    cfg.knowledge.jira = crate::knowledge::test_support::service("http://127.0.0.1:9/jira", "t"); // refused
    let (url, proxy) = serve_proxy(cfg).await;
    let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = heard.clone();
    proxy.observe_calls(Arc::new(move |call| sink.lock().unwrap().push((call.client, call.service.id(), call.done, call.failed))));
    let read = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "read", "arguments": {"id": "jira:ABC-1"}}});
    let response = http().post(&url).header("User-Agent", "claude-code/2.1.0 (cli)").json(&read).send().await.unwrap();
    let answer: Value = response.json().await.unwrap();
    assert_eq!(answer["result"]["isError"], true); // nothing listens there; still talked to
    assert_eq!(*heard.lock().unwrap(), [("claude_code", "jira", false, false), ("claude_code", "jira", true, true)]);
    // A system that is not connected is not talked to.
    let other = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "read", "arguments": {"id": "confluence:1"}}});
    rpc(&url, other).await;
    assert_eq!(heard.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn tool_calls_go_to_the_request_log() {
    let mut cfg = Config::default();
    cfg.knowledge.jira = crate::knowledge::test_support::service("http://127.0.0.1:9/jira", "t"); // refused
    let (url, proxy) = serve_proxy(cfg).await;
    let ended = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = ended.clone();
    proxy.observe(Arc::new(move |record: &Record| {
        if record.state != RequestState::Running {
            sink.lock().unwrap().push(record.clone());
        }
    }));
    let call = |id: u32, name: &str, arguments: Value| json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
    let read = http().post(&url).header("User-Agent", "claude-cli/2.1.0 (external, cli)").json(&call(1, "read", json!({"id": "jira:ABC-1"}))).send().await.unwrap();
    let read: Value = read.json().await.unwrap();
    rpc(&url, call(2, "search", json!({"query": "決済", "sources": ["confluence"]}))).await;

    let ended = ended.lock().unwrap();
    assert_eq!(ended.len(), 2);
    let (failed, found) = (&ended[0], &ended[1]);
    assert_eq!(failed.client, "claude_code");
    assert_eq!(failed.state, RequestState::Error);
    assert_eq!(failed.error.as_ref().unwrap().message, read["result"]["content"][0]["text"].as_str().unwrap());
    let mcp = failed.mcp.as_ref().unwrap();
    assert_eq!((mcp.tool.as_str(), &mcp.arguments), ("read", &json!({"id": "jira:ABC-1"})));
    assert_eq!(mcp.systems, [SystemCall { system: "jira".into(), failed: true }]);
    assert_eq!(failed.output_chars, failed.error.as_ref().unwrap().message.chars().count());
    assert!(!failed.dumped && failed.model.is_none() && failed.client_model.is_empty());

    assert_eq!(found.state, RequestState::Done);
    assert_eq!(found.mcp.as_ref().unwrap().arguments["query"], "決済");
    assert!(found.mcp.as_ref().unwrap().systems.is_empty()); // Confluence is not connected: not talked to
    assert!(found.output_chars > 0 && found.error.is_none());
    assert_ne!(failed.id, found.id);
}

#[tokio::test]
async fn a_picture_is_handed_over_as_a_path_and_to_the_clients_that_show_it_as_an_image() {
    use wiremock::matchers::{method, path};
    let bitbucket = wiremock::MockServer::start().await;
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    for (name, bytes) in [("shot.png", png.to_vec()), ("big.png", [png.as_slice(), &vec![0; MAX_INLINE_PICTURE as usize]].concat())] {
        wiremock::Mock::given(method("GET"))
            .and(path(format!("/rest/api/1.0/projects/TP/repos/pos/raw/{name}")))
            .respond_with(wiremock::ResponseTemplate::new(200).insert_header("content-type", "image/png").set_body_bytes(bytes))
            .mount(&bitbucket)
            .await;
    }
    let mut cfg = Config::default();
    cfg.knowledge.bitbucket = crate::knowledge::test_support::service(&bitbucket.uri(), "t");
    let fake = FakeTachyon::start().await;
    let dir = crate::testing::temp_dir("mcp-originals");
    let store = crate::attachments::AttachmentStore::new(None);
    let proxy = Proxy::new(fake.client(), store, Arc::new(cfg), None, None, Some(dir.clone()), None);
    let url = serve_this(fake, proxy).await;
    let read = |agent: &'static str, arguments: Value| {
        let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "read", "arguments": arguments}});
        let sent = http().post(&url).header("User-Agent", agent).json(&call).send();
        async move { sent.await.unwrap().json::<Value>().await.unwrap()["result"].take() }
    };

    let shown = read("claude-code/2.1.333 (cli)", json!({"id": "bitbucket:TP/pos/shot.png"})).await;
    let content = shown["content"].as_array().unwrap();
    let text = content[0]["text"].as_str().unwrap();
    assert_eq!((shown["isError"].as_bool(), content.len()), (Some(false), 2), "{shown}");
    assert!(text.contains("Saved on this computer: ") && text.ends_with("\nThe picture is in this result as well."), "{text}");
    let data = base64::engine::general_purpose::STANDARD.encode(png);
    assert_eq!(content[1], json!({"type": "image", "data": data, "mimeType": "image/png"}));
    let saved = text.split("Saved on this computer: ").nth(1).unwrap().split(" (").next().unwrap();
    assert!(std::path::Path::new(saved).starts_with(&dir) && std::fs::read(saved).unwrap() == png, "{saved}");

    // A client not known to show images gets the path alone; so does every client for a big one.
    let told = read("kiro-cli/1.27", json!({"id": "bitbucket:TP/pos/shot.png"})).await;
    let content = told["content"].as_array().unwrap();
    assert!(content.len() == 1 && !content[0]["text"].as_str().unwrap().contains("in this result"), "{told}");
    let big = read("opencode/latest/2.4.3/cli", json!({"id": "bitbucket:TP/pos/big.png", "original": "true"})).await;
    assert_eq!(big["content"].as_array().unwrap().len(), 1, "{big}");
    assert!(big["content"][0]["text"].as_str().unwrap().contains("big.png (3.0 MB)"), "{big}");

    let bad = read("x", json!({"id": "bitbucket:TP/pos/shot.png", "original": 1})).await;
    assert!(bad["isError"] == true && bad["content"][0]["text"] == "original must be true or false", "{bad}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_offset_is_read_however_it_is_written() {
    assert_eq!(flag_of(&Value::Null), Some(false));
    assert_eq!((flag_of(&json!(true)), flag_of(&json!(" True ")), flag_of(&json!("false"))), (Some(true), Some(true), Some(false)));
    assert_eq!((flag_of(&json!("yes")), flag_of(&json!(1))), (None, None));
    assert_eq!(offset_of(&Value::Null), Some(0));
    assert_eq!(offset_of(&json!(20000)), Some(20000));
    assert_eq!(offset_of(&json!(20000.0)), Some(20000));
    assert_eq!(offset_of(&json!(" 20000 ")), Some(20000));
    for bad in [json!(-1), json!(1.5), json!("far"), json!([20000])] {
        assert_eq!(offset_of(&bad), None, "{bad}");
    }
}

#[tokio::test]
async fn web_pages_and_wrong_keys_are_refused() {
    let mut cfg = Config::default();
    cfg.server.api_key = "k".into();
    let url = serve(cfg).await;
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
    let from_page = http().post(&url).header("Origin", "https://evil.example").header("Authorization", "Bearer k").json(&ping).send().await.unwrap();
    assert_eq!(from_page.status(), 403);
    let no_key = http().post(&url).json(&ping).send().await.unwrap();
    assert_eq!(no_key.status(), 401);
    let ok = http().post(&url).header("Origin", "http://127.0.0.1:8787").header("Authorization", "Bearer k").json(&ping).send().await.unwrap();
    assert_eq!(ok.status(), 200);
}
