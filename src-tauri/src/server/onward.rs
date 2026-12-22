//! Claude Code that keeps its own models (routing/claude.rs keeps_its_models) sends their
//! requests here too, with its own credential: those go on to Anthropic as they are, and the
//! answer comes back as it is. A request is such a one when it has the route header, a
//! credential that is not the proxy's key, and a model that is not Tachyon's. Codex does the same
//! under an address of its own (responses.rs), whose requests go on to OpenAI.
//!
//! Nothing of them is kept: no record in the request log, no dump, and the credential is neither
//! read nor logged. The app quitting does not wait for them either.

use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{header, HeaderMap, HeaderName, Method, Uri};
use axum::response::Response;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::Value;

use super::blocks::THINKING_SIGNATURE;
use super::{error_response, Proxy};
use crate::json::str_of;
use crate::net::{self, ThroughProxy};
use crate::routing::{client_key, MODEL_PREFIX, ROUTE_HEADER};

const ANTHROPIC: &str = "https://api.anthropic.com";
/// Where Codex sends its requests by itself: with a ChatGPT login, and with an API key.
const CHATGPT: &str = "https://chatgpt.com/backend-api/codex";
const OPENAI: &str = "https://api.openai.com/v1";
/// Debug builds: another address than ANTHROPIC, and than both of OpenAI's, to try this against
/// a stand-in.
#[cfg(debug_assertions)]
const ADDRESSES: [&str; 2] = ["TACHYON_ANTHROPIC_URL", "TACHYON_OPENAI_URL"];

/// Where the requests go on to, and the client that sends them.
pub(super) struct Onward {
    anthropic: String,
    chatgpt: String,
    openai: String,
    http: reqwest::Client,
}

impl Onward {
    pub(super) fn real() -> Self {
        #[cfg(debug_assertions)]
        {
            let [anthropic, openai] = ADDRESSES.map(|name| std::env::var(name).ok().filter(|url| !url.trim().is_empty()));
            if anthropic.is_some() || openai.is_some() {
                log::warn!("requests for the clients' own models go to {anthropic:?} and {openai:?} (None: the real one)");
                let openai = |real: &str| openai.clone().unwrap_or_else(|| real.to_string());
                return Self::to(anthropic.as_deref().unwrap_or(ANTHROPIC), &openai(CHATGPT), &openai(OPENAI));
            }
        }
        Self::to(ANTHROPIC, CHATGPT, OPENAI)
    }

    pub(super) fn to(anthropic: &str, chatgpt: &str, openai: &str) -> Self {
        let [anthropic, chatgpt, openai] = [anthropic, chatgpt, openai].map(|url| url.trim().trim_end_matches('/').to_string());
        // A stand-in on this PC is reached without a proxy.
        let local = |url: &String| ["http://127.0.0.1", "http://localhost"].iter().any(|host| url.starts_with(host));
        let builder = if [&anthropic, &chatgpt, &openai].into_iter().all(local) { net::builder().no_proxy() } else { net::client() };
        // No time limit on the answer: a stream runs as long as the model writes.
        // A redirect is the client's to follow: followed here, its key would go wherever that leads.
        let http = builder.redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(30)).build().expect("an HTTP client");
        Self { anthropic, chatgpt, openai, http }
    }
}

/// Where one request goes on to.
pub(super) struct To {
    whose: Whose,
    /// With its query.
    path: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Whose {
    Anthropic,
    ChatGpt,
    OpenAi,
}

impl To {
    fn anthropic(uri: &Uri) -> Self {
        Self { whose: Whose::Anthropic, path: uri.path_and_query().map_or(uri.path(), |path| path.as_str()).to_string() }
    }

    /// OpenAI's address for the credential Codex sent: an API key's is another than a ChatGPT
    /// login's.
    pub(super) fn openai(headers: &HeaderMap, path: &str, query: Option<&str>) -> Self {
        let bearer = headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok()).unwrap_or_default();
        let key = bearer.strip_prefix("Bearer ").is_some_and(|token| token.starts_with("sk-"));
        let whose = if key { Whose::OpenAi } else { Whose::ChatGpt };
        Self { whose, path: query.map_or_else(|| path.to_string(), |query| format!("{path}?{query}")) }
    }
}

/// The request comes from a Claude Code that keeps its own login: it has the route header, and
/// its credential is not the proxy's key (a session from before the login was found still sends
/// that one, and all of its requests are Tachyon's).
pub(super) fn own_credential(proxy: &Proxy, headers: &HeaderMap) -> bool {
    if !headers.contains_key(ROUTE_HEADER) {
        return false;
    }
    let key = client_key(&proxy.cfg().server.api_key);
    let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or_default();
    let bearer = text("authorization");
    bearer.strip_prefix("Bearer ").unwrap_or(bearer).trim() != key && text("x-api-key") != key
}

/// The answer to a request with a model in its body (/v1/messages, count_tokens), when it is one
/// that goes on to Anthropic; None: it is Tachyon's.
pub(super) async fn take(proxy: &Proxy, method: &Method, uri: &Uri, headers: &HeaderMap, body: &Bytes) -> Option<Response> {
    /// Read without building the whole body: it can be megabytes.
    #[derive(Deserialize)]
    struct Asked<'a> {
        #[serde(borrow, default)]
        model: std::borrow::Cow<'a, str>,
    }
    if !own_credential(proxy, headers) {
        return None;
    }
    let asked = serde_json::from_slice::<Asked>(body).ok()?;
    if asked.model.trim().to_lowercase().starts_with(MODEL_PREFIX) {
        return None;
    }
    let body = without_our_blocks(body).map_or_else(|| body.clone(), Bytes::from);
    Some(pass_on(proxy, method, To::anthropic(uri), headers, body).await)
}

/// Headers that belong to one connection, not to the request or the answer.
const HOP: [HeaderName; 8] = [
    header::CONNECTION,
    header::CONTENT_LENGTH,
    header::HOST,
    header::PROXY_AUTHORIZATION,
    header::TE,
    header::TRAILER,
    header::TRANSFER_ENCODING,
    header::UPGRADE,
];

fn passed(name: &HeaderName) -> bool {
    !HOP.contains(name) && name != ROUTE_HEADER && name.as_str() != "keep-alive" && name.as_str() != "proxy-connection"
}

/// A path the proxy does not have, asked by a Claude Code that keeps its own login.
pub(super) async fn pass_on_path(proxy: &Proxy, method: &Method, uri: &Uri, headers: &HeaderMap, body: Bytes) -> Response {
    pass_on(proxy, method, To::anthropic(uri), headers, body).await
}

/// Send the request on as it is, and answer with what comes back as it is.
pub(super) async fn pass_on(proxy: &Proxy, method: &Method, to: To, headers: &HeaderMap, body: Bytes) -> Response {
    let onward = proxy.onward();
    let (base, client) = match to.whose {
        Whose::Anthropic => (&onward.anthropic, "Claude Code"),
        Whose::ChatGpt => (&onward.chatgpt, "Codex"),
        Whose::OpenAi => (&onward.openai, "Codex"),
    };
    let mut request = onward.http.request(method.clone(), format!("{base}{}", to.path)).body(body);
    for (name, value) in headers.iter().filter(|(name, _)| passed(name)) {
        request = request.header(name, value);
    }
    let answer = match request.send_through_proxy().await {
        Ok(answer) => answer,
        Err(e) => {
            // Without the address (it is in every message) and without anything of the request.
            let why = e.without_url().to_string();
            log::warn!("could not pass a request for one of {client}'s own models on to {base}: {why}");
            return error_response(502, &format!("Tachyon to API could not reach {base}: {why}"));
        }
    };
    let mut response = Response::builder().status(answer.status());
    for (name, value) in answer.headers().iter().filter(|(name, _)| passed(name)) {
        response = response.header(name, value);
    }
    // Ends with the client's connection, and when the app quits without waiting.
    let stream = answer.bytes_stream().take_until(proxy.force.clone().cancelled_owned());
    response.body(Body::from_stream(stream)).unwrap_or_else(|e| error_response(502, &e.to_string()))
}

/// What a conversation can hold of the proxy's own making: only then is the body read.
const MARKS: [&[u8]; 2] = [THINKING_SIGNATURE.as_bytes(), b"encrypted_content"];

/// The conversation went through Tachyon before (the user picked another model with /model):
/// its history has blocks only this proxy could have made, which Anthropic refuses. They are
/// left out: the thinking the proxy signed itself, and its web searches (the answer written from
/// them stays). None: there are none, and the body goes on byte for byte.
fn without_our_blocks(body: &[u8]) -> Option<Vec<u8>> {
    if !MARKS.iter().any(|mark| body.windows(mark.len()).any(|window| window == *mark)) {
        return None;
    }
    let mut request: Value = serde_json::from_slice(body).ok()?;
    let messages = request.get_mut("messages")?.as_array_mut()?;
    let mut changed = false;
    for message in messages.iter_mut().filter(|message| message["role"] == "assistant") {
        let Some(blocks) = message.get_mut("content").and_then(Value::as_array_mut) else { continue };
        let searches: Vec<String> = blocks.iter().filter(|block| our_search(block)).map(|block| str_of(&block["tool_use_id"]).to_string()).collect();
        let before = blocks.len();
        blocks.retain(|block| {
            let asked = block["type"] == "server_tool_use" && searches.iter().any(|id| block["id"] == id.as_str());
            !(asked || our_search(block) || our_thinking(block))
        });
        changed |= blocks.len() != before;
    }
    if !changed {
        return None;
    }
    // A turn that was nothing else is left out whole (Anthropic takes two user turns in a row).
    messages.retain(|message| message["content"].as_array().is_none_or(|blocks| !blocks.is_empty()));
    serde_json::to_vec(&request).ok()
}

/// Thinking with the proxy's signature, or with none (a reply that was cut off before it).
fn our_thinking(block: &Value) -> bool {
    block["type"] == "thinking" && [THINKING_SIGNATURE, ""].contains(&str_of(&block["signature"]))
}

/// A web search of the proxy's (Blocks::web_search): its results carry no encrypted content.
fn our_search(block: &Value) -> bool {
    block["type"] == "web_search_tool_result"
        && block["content"].as_array().is_some_and(|pages| !pages.is_empty() && pages.iter().all(|page| page["encrypted_content"] == ""))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::attachments::AttachmentStore;
    use crate::config::Config;
    use crate::requests::Record;
    use crate::server::router;
    use crate::testing::{output, FakeTachyon};

    /// A proxy in front of a fake Tachyon and a stand-in for Anthropic; the records of its
    /// request log are counted.
    async fn serve(fake: &FakeTachyon, anthropic: &MockServer, api_key: &str) -> (String, Arc<std::sync::Mutex<Vec<Record>>>) {
        let mut cfg = Config::default();
        cfg.server.api_key = api_key.into();
        let proxy = Proxy::new(fake.client(), AttachmentStore::new(None), Arc::new(cfg), None, None, None, None);
        assert!(proxy.onward.set(Onward::to(&anthropic.uri(), &anthropic.uri(), &anthropic.uri())).is_ok());
        let records = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = records.clone();
        proxy.observe(Arc::new(move |record: &Record| seen.lock().unwrap().push(record.clone())));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router(proxy)).await.unwrap() });
        (url, records)
    }

    fn http() -> reqwest::Client {
        net::builder().no_proxy().build().unwrap()
    }

    fn ask(model: &str) -> Value {
        json!({"model": model, "max_tokens": 10, "messages": [{"role": "user", "content": "hi"}]})
    }

    #[tokio::test]
    async fn claude_codes_own_models_go_on_to_anthropic_as_they_are() {
        let fake = FakeTachyon::start().await;
        fake.script(vec![vec![output("from Tachyon")], vec![output("from Tachyon")], vec![output("from Tachyon")]]);
        let anthropic = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/messages"))
            .and(query_param("beta", "true"))
            .and(header("authorization", "Bearer sk-ant-oat-theirs"))
            .and(header("anthropic-beta", "oauth-2025-04-20"))
            .respond_with(ResponseTemplate::new(200).insert_header("request-id", "req_1").set_body_json(json!({"from": "Anthropic"})))
            .mount(&anthropic)
            .await;
        Mock::given(method("POST")).and(path("/v1/messages/count_tokens")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"input_tokens": 7}))).mount(&anthropic).await;
        let (url, records) = serve(&fake, &anthropic, "").await;
        let own = |body: &Value| {
            http()
                .post(format!("{url}/v1/messages?beta=true"))
                .header(ROUTE_HEADER, "tachyon-proxy")
                .header("authorization", "Bearer sk-ant-oat-theirs")
                .header("anthropic-beta", "oauth-2025-04-20")
                .json(body)
        };

        // One of its own models: Anthropic's answer, status and headers, and no record of it.
        let answer = own(&ask("claude-opus-5-5")).send().await.unwrap();
        assert_eq!((answer.status().as_u16(), answer.headers()["request-id"].to_str().unwrap()), (200, "req_1"));
        assert_eq!(answer.json::<Value>().await.unwrap(), json!({"from": "Anthropic"}));
        let sent = &anthropic.received_requests().await.unwrap()[0];
        assert_eq!(sent.body, serde_json::to_vec(&ask("claude-opus-5-5")).unwrap(), "byte for byte");
        assert!(!sent.headers.contains_key(ROUTE_HEADER));
        assert!(records.lock().unwrap().is_empty());
        assert!(fake.state().payloads().is_empty());

        // Counting tokens for it too.
        let count = http().post(format!("{url}/v1/messages/count_tokens")).header(ROUTE_HEADER, "tachyon-proxy").header("x-api-key", "theirs").json(&ask("claude-opus-5-5"));
        assert_eq!(count.send().await.unwrap().json::<Value>().await.unwrap(), json!({"input_tokens": 7}));

        // A Tachyon row of /model, with the same login: Tachyon's.
        let answer: Value = own(&ask("tachyon/opus-5-5")).send().await.unwrap().json().await.unwrap();
        assert_eq!(answer["content"][0]["text"], "from Tachyon");
        assert_eq!(fake.state().payloads()[0]["modelName"], "CLAUDE_OPUS_5_5");
        assert_eq!(records.lock().unwrap().last().unwrap().client_model, "tachyon/opus-5-5");

        // Without the header (any other client), and from a session that still sends the proxy's
        // key (it started before the login was found): Tachyon's, whatever the model.
        let plain = http().post(format!("{url}/v1/messages")).header("authorization", "Bearer sk-ant-oat-theirs").json(&ask("claude-opus-5-5"));
        assert_eq!(plain.send().await.unwrap().json::<Value>().await.unwrap()["content"][0]["text"], "from Tachyon");
        assert_eq!(anthropic.received_requests().await.unwrap().len(), 2);
        let old = http().post(format!("{url}/v1/messages")).header(ROUTE_HEADER, "tachyon-proxy").header("authorization", "Bearer tachyon-proxy").json(&ask("claude-opus-5-5"));
        assert_eq!(old.send().await.unwrap().json::<Value>().await.unwrap()["content"][0]["text"], "from Tachyon");
        assert_eq!(anthropic.received_requests().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn anthropics_errors_and_other_paths_pass_through() {
        let fake = FakeTachyon::start().await;
        let anthropic = MockServer::start().await;
        let refused = json!({"type": "error", "error": {"type": "rate_limit_error", "message": "slow down"}});
        Mock::given(method("POST")).and(path("/v1/messages")).respond_with(ResponseTemplate::new(429).insert_header("retry-after", "3").set_body_json(&refused)).mount(&anthropic).await;
        Mock::given(method("HEAD")).and(path("/api/hello")).respond_with(ResponseTemplate::new(204)).mount(&anthropic).await;
        let (url, _) = serve(&fake, &anthropic, "secret").await;

        // The proxy's key is in the route header, Claude Code's own credential where it always is.
        let own = |key: &'static str| http().post(format!("{url}/v1/messages")).header(ROUTE_HEADER, key).header("x-api-key", "sk-ant-api-theirs").json(&ask("claude-haiku-5-5"));
        let answer = own("secret").send().await.unwrap();
        assert_eq!((answer.status().as_u16(), answer.headers()["retry-after"].to_str().unwrap()), (429, "3"));
        assert_eq!(answer.json::<Value>().await.unwrap(), refused);
        assert_eq!(own("wrong").send().await.unwrap().status(), 401);
        assert_eq!(anthropic.received_requests().await.unwrap().len(), 1);

        // A path the proxy does not have: Anthropic's for such a client, nobody's otherwise.
        let hello = |key: Option<&'static str>| {
            let request = http().head(format!("{url}/api/hello"));
            key.map_or(request.try_clone().unwrap(), |key| request.header(ROUTE_HEADER, key).header("authorization", "Bearer theirs"))
        };
        assert_eq!(hello(Some("secret")).send().await.unwrap().status(), 204);
        assert_eq!(hello(Some("wrong")).send().await.unwrap().status(), 401);

        // A redirect goes back to the client: its key does not go where that leads.
        let elsewhere = MockServer::start().await;
        Mock::given(path("/moved")).respond_with(ResponseTemplate::new(307).insert_header("location", format!("{}/x", elsewhere.uri()))).mount(&anthropic).await;
        let client = crate::net::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        let moved = client.get(format!("{url}/moved")).header(ROUTE_HEADER, "secret").header("x-api-key", "theirs").send().await.unwrap();
        assert_eq!((moved.status().as_u16(), moved.headers()["location"].to_str().unwrap()), (307, format!("{}/x", elsewhere.uri()).as_str()));
        assert!(elsewhere.received_requests().await.unwrap().is_empty());
        assert_eq!(hello(None).send().await.unwrap().status(), 404);
    }

    #[tokio::test]
    async fn an_anthropic_that_cannot_be_reached_is_an_error_the_client_understands() {
        let fake = FakeTachyon::start().await;
        let proxy = Proxy::new(fake.client(), AttachmentStore::new(None), Arc::new(Config::default()), None, None, None, None);
        // A port nothing listens on.
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let nowhere = format!("http://{}", free.local_addr().unwrap());
        drop(free);
        assert!(proxy.onward.set(Onward::to(&nowhere, &nowhere, &nowhere)).is_ok());
        let mut headers = HeaderMap::new();
        headers.insert(ROUTE_HEADER, "tachyon-proxy".parse().unwrap());
        headers.insert("authorization", "Bearer theirs".parse().unwrap());
        let body = Bytes::from(serde_json::to_vec(&ask("claude-opus-5-5")).unwrap());
        let answer = take(&proxy, &Method::POST, &"/v1/messages".parse().unwrap(), &headers, &body).await.unwrap();
        assert_eq!(answer.status(), 502);
        let text = axum::body::to_bytes(answer.into_body(), 10_000).await.unwrap();
        let error: Value = serde_json::from_slice(&text).unwrap();
        assert_eq!(error["error"]["type"], "api_error");
        assert!(!error["error"]["message"].as_str().unwrap().contains("theirs"));
    }

    #[test]
    fn blocks_of_the_proxys_own_making_are_left_out() {
        let theirs = json!({"type": "thinking", "thinking": "real", "signature": "EqQBCkYIBxgC"});
        let body = |messages: Value| serde_json::to_vec(&json!({"model": "claude-opus-5-5", "messages": messages})).unwrap();
        let cleaned = |messages: Value| without_our_blocks(&body(messages)).map(|bytes| serde_json::from_slice::<Value>(&bytes).unwrap()["messages"].take());

        // Nothing of ours: not touched (a text that names the proxy is only read).
        assert_eq!(cleaned(json!([{"role": "user", "content": "hi"}, {"role": "assistant", "content": [theirs]}])), None);
        assert_eq!(cleaned(json!([{"role": "user", "content": "what is tachyon-proxy?"}])), None);
        let real_search = json!({"type": "web_search_tool_result", "tool_use_id": "srvtoolu_1", "content": [{"type": "web_search_result", "url": "u", "encrypted_content": "Eo8B"}]});
        assert_eq!(cleaned(json!([{"role": "assistant", "content": [real_search]}])), None);

        let history = json!([
            {"role": "user", "content": "search"},
            {"role": "assistant", "content": [
                {"type": "thinking", "thinking": "hm", "signature": THINKING_SIGNATURE},
                {"type": "server_tool_use", "id": "srvtoolu_a", "name": "web_search", "input": {"query": "q"}},
                {"type": "web_search_tool_result", "tool_use_id": "srvtoolu_a", "content": [{"type": "web_search_result", "url": "u", "title": "t", "encrypted_content": "", "page_age": null}]},
                {"type": "text", "text": "found"},
                {"type": "tool_use", "id": "toolu_1", "name": "Read", "input": {}},
            ]},
            {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_1", "content": "x"}]},
            {"role": "assistant", "content": [{"type": "thinking", "thinking": "cut off", "signature": ""}]},
            {"role": "user", "content": "go on"},
            {"role": "assistant", "content": [theirs, {"type": "text", "text": "ok"}]},
        ]);
        assert_eq!(
            cleaned(history),
            Some(json!([
                {"role": "user", "content": "search"},
                {"role": "assistant", "content": [{"type": "text", "text": "found"}, {"type": "tool_use", "id": "toolu_1", "name": "Read", "input": {}}]},
                {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_1", "content": "x"}]},
                {"role": "user", "content": "go on"},
                {"role": "assistant", "content": [{"type": "thinking", "thinking": "real", "signature": "EqQBCkYIBxgC"}, {"type": "text", "text": "ok"}]},
            ]))
        );
    }
}
