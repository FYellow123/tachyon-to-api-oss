//! Codex's requests over HTTP: against a fake Tachyon, and a stand-in for OpenAI.

use std::sync::Mutex;

use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;
use crate::attachments::AttachmentStore;
use crate::config::Config;
use crate::requests::{Record, State as RequestState};
use crate::server::onward::Onward;
use crate::server::router;
use crate::testing::{output, FakeTachyon};

struct Served {
    url: String,
    records: Arc<Mutex<Vec<Record>>>,
}

/// A proxy before `fake` and `openai`: with a ChatGPT login under /chatgpt, with a key under /api.
async fn serve(fake: &FakeTachyon, openai: &MockServer, api_key: &str) -> Served {
    let mut cfg = Config::default();
    cfg.server.api_key = api_key.into();
    let proxy = Proxy::new(fake.client(), AttachmentStore::new(None), Arc::new(cfg), None, None, None, None);
    let [chatgpt, api] = ["chatgpt", "api"].map(|name| format!("{}/{name}", openai.uri()));
    assert!(proxy.onward.set(Onward::to(&openai.uri(), &chatgpt, &api)).is_ok());
    let records = Arc::new(Mutex::new(Vec::new()));
    let seen = records.clone();
    proxy.observe(Arc::new(move |record: &Record| seen.lock().unwrap().push(record.clone())));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router(proxy)).await.unwrap() });
    Served { url, records }
}

fn http() -> reqwest::Client {
    crate::net::builder().no_proxy().build().unwrap()
}

fn ask(model: &str, stream: bool) -> Value {
    let exec = json!({"type": "function", "name": "exec_command", "parameters": {"type": "object"}});
    json!({"model": model, "stream": stream, "store": false, "tools": [exec, {"type": "web_search"}], "input": [
        {"type": "message", "role": "developer", "content": [{"type": "input_text", "text": "You are Codex."}]},
        {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "hi"}]},
    ]})
}

fn events(text: &str) -> Vec<Value> {
    text.lines().filter_map(|line| line.strip_prefix("data: ")).map(|data| serde_json::from_str(data).unwrap()).collect()
}

fn done(events: &[Value]) -> Vec<Value> {
    events.iter().filter(|e| e["type"] == "response.output_item.done").map(|e| e["item"].clone()).collect()
}

#[tokio::test]
async fn a_codex_without_a_login_works_in_one_tachyon_chat() {
    let fake = FakeTachyon::start().await;
    let search = json!({"event_type": "tool_call", "tool_name": "web_explore", "tool_arguments": {"input": "codex"}});
    fake.script(vec![
        vec![output("Let me see."), search, output("<tool_call>{\"name\": \"exec_command\", \"arguments\": {\"cmd\": \"ls\"}}</tool_call>")],
        vec![output("One file.")],
    ]);
    let openai = MockServer::start().await;
    let served = serve(&fake, &openai, "").await;
    let send = |body: Value| http().post(format!("{}/v1/responses", served.url)).header("user-agent", "codex_cli_rs/0.179.0 (Windows)").bearer_auth("tachyon-proxy").json(&body).send();

    let mut body = ask("tachyon/claude-opus-5-5", true);
    let first = events(&send(body.clone()).await.unwrap().text().await.unwrap());
    let items = done(&first);
    let kinds: Vec<&str> = items.iter().map(|item| str_of(&item["type"])).collect();
    assert_eq!(kinds, ["message", "web_search_call", "function_call"]);
    assert_eq!(items[1]["action"], json!({"type": "search", "query": "codex"}));
    assert_eq!(first.last().unwrap()["type"], "response.completed");

    // The next turn holds what Codex keeps of the first: it goes on in the same chat.
    let input = body["input"].as_array_mut().unwrap();
    input.extend(items.iter().cloned());
    input.push(json!({"type": "function_call_output", "call_id": items[2]["call_id"], "output": "a.txt"}));
    let second = events(&send(body).await.unwrap().text().await.unwrap());
    assert_eq!(done(&second)[0]["content"][0]["text"], "One file.");
    let records = served.records.lock().unwrap();
    let finished: Vec<&Record> = records.iter().filter(|r| r.state == RequestState::Done).collect();
    assert_eq!(finished.iter().map(|r| r.chat.as_deref().unwrap()).collect::<Vec<_>>(), ["first", "continued"]);
    assert_eq!((finished[0].client.as_str(), finished[0].model.as_deref()), ("codex", Some("CLAUDE_OPUS_5_5")));
}

#[tokio::test]
async fn a_reply_that_is_not_streamed_and_requests_that_make_no_sense() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output("Hello")]]);
    let served = serve(&fake, &MockServer::start().await, "k").await;
    let post = |key: &str, body: Value| http().post(format!("{}/v1/responses", served.url)).bearer_auth(key).json(&body).send();
    let whole: Value = post("k", ask("tachyon/claude-opus-5-5", false)).await.unwrap().json().await.unwrap();
    assert_eq!((str_of(&whole["object"]), str_of(&whole["output"][0]["content"][0]["text"])), ("response", "Hello"));
    assert_eq!(post("wrong", ask("x", false)).await.unwrap().status(), 401);
    let refused = post("k", json!({"previous_response_id": "resp_1", "input": "x"})).await.unwrap();
    assert_eq!(refused.status(), 400);
    assert_eq!(refused.json::<Value>().await.unwrap()["error"]["code"], "invalid_prompt");
}

#[tokio::test]
async fn with_its_own_login_only_tachyons_models_are_answered_here() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output("from Tachyon")]]);
    let openai = MockServer::start().await;
    let own = Mock::given(method("POST"))
        .and(path("/chatgpt/responses"))
        .and(header("authorization", "Bearer eyJ.login"))
        .and(header("chatgpt-account-id", "acct"))
        .and(header("content-encoding", "zstd"));
    own.respond_with(ResponseTemplate::new(200).insert_header("x-models-etag", "e").set_body_string("theirs")).expect(1).mount(&openai).await;
    Mock::given(method("POST")).and(path("/chatgpt/alpha/search")).respond_with(ResponseTemplate::new(418)).expect(1).mount(&openai).await;
    let served = serve(&fake, &openai, "").await;
    let packed = |body: Value| zstd::encode_all(body.to_string().as_bytes(), 3).unwrap();
    let send = |path: &str, body: Vec<u8>| {
        let request = http().post(format!("{}/codex{path}", served.url)).bearer_auth("eyJ.login").header("chatgpt-account-id", "acct");
        request.header("content-encoding", "zstd").header("content-type", "application/json").body(body).send()
    };
    let theirs = send("/responses", packed(ask("gpt-6.1-sol", true))).await.unwrap();
    assert_eq!(theirs.headers()["x-models-etag"], "e");
    assert_eq!(theirs.text().await.unwrap(), "theirs");
    assert!(served.records.lock().unwrap().is_empty(), "their own requests are not recorded");
    let ours = events(&send("/responses", packed(ask("tachyon/claude-opus-5-5", true))).await.unwrap().text().await.unwrap());
    assert_eq!(done(&ours)[0]["content"][0]["text"], "from Tachyon");
    assert_eq!(send("/alpha/search", packed(json!({}))).await.unwrap().status(), 418);
    // It asks for a WebSocket first.
    assert_eq!(http().get(format!("{}/codex/responses", served.url)).header("upgrade", "websocket").send().await.unwrap().status(), 426);
}

#[tokio::test]
async fn what_the_proxy_made_does_not_go_on_to_openai() {
    let fake = FakeTachyon::start().await;
    let openai = MockServer::start().await;
    let clean = json!({"input": [{"type": "message", "role": "user", "content": "hi"}, {"type": "message", "role": "assistant", "content": "a"}]});
    Mock::given(method("POST")).and(path("/api/responses")).and(body_partial_json(clean)).respond_with(ResponseTemplate::new(200)).expect(1).mount(&openai).await;
    let served = serve(&fake, &openai, "").await;
    let body = json!({"model": "gpt-6.1-sol", "input": [
        {"type": "message", "role": "user", "content": "hi"},
        {"type": "reasoning", "id": "rs_tachyon1", "summary": [], "encrypted_content": null},
        {"type": "message", "id": "msg_tachyon1", "role": "assistant", "content": "a"},
    ]});
    let answer = http().post(format!("{}/codex/responses", served.url)).bearer_auth("sk-theirs").json(&body).send().await.unwrap();
    assert_eq!(answer.status(), 200);
}

#[tokio::test]
async fn tachyons_models_stand_after_openais() {
    let fake = FakeTachyon::start().await;
    let openai = MockServer::start().await;
    let theirs = json!({"models": [{"slug": "gpt-6.1-sol", "priority": 1, "kept": true}]});
    Mock::given(method("GET"))
        .and(path("/chatgpt/models"))
        .and(query_param("client_version", "0.179.0"))
        .respond_with(ResponseTemplate::new(200).insert_header("etag", "\"1\"").set_body_json(theirs))
        .mount(&openai)
        .await;
    let served = serve(&fake, &openai, "secret").await;
    let key = codex_path_key("secret").unwrap();
    let list = |base: String| http().get(format!("{}{base}/models?client_version=0.179.0", served.url)).bearer_auth("eyJ.login").send();
    let answer = list(format!("/codex/{key}")).await.unwrap();
    assert_eq!(answer.headers()["etag"], "\"1\"");
    let models: Value = answer.json().await.unwrap();
    let models = models["models"].as_array().unwrap();
    assert_eq!(models[0], json!({"slug": "gpt-6.1-sol", "priority": 1, "kept": true}));
    assert!(models.len() > 1 && models[1..].iter().all(|m| str_of(&m["slug"]).starts_with("tachyon/") && str_of(&m["display_name"]).ends_with("(Tachyon)")));
    // The key the proxy has is part of the address.
    assert_eq!(list("/codex".into()).await.unwrap().status(), 404);
    assert_eq!(list("/codex/secret".into()).await.unwrap().status(), 404);
}

#[test]
fn errors_codex_understands() {
    assert_eq!(failure(401, "log in", false).0, 400); // or Codex would renew its own login
    assert_eq!(failure(403, "no credits", false).1["error"]["code"], "invalid_prompt");
    assert_eq!(failure(400, "too long", true).1["error"]["code"], "context_length_exceeded");
    assert_eq!((failure(503, "x", false).0, str_of(&failure(503, "x", false).1["error"]["code"]).to_string()), (503, "tachyon_error".into()));
    assert_eq!(failed_event(400, "too long", true)["response"]["error"]["code"], "context_length_exceeded");
}
