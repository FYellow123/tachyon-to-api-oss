use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use wiremock::ResponseTemplate;

use super::*;
use crate::attachments::AttachmentStore;
use crate::config::Config;
use crate::prompt::{DROPPED_AFTER_CALLS, NATIVE_CALL_FOLLOW_UP};
use crate::server::{router, Proxy};
use crate::tachyon::read_tab_ids;
use crate::testing::{events as reply, output, temp_dir, FakeTachyon};

const MODEL: &str = "claude-opus-5-5";

struct Bridge {
    fake: FakeTachyon,
    proxy: Arc<Proxy>,
    url: String,
}

async fn bridge_with(change: impl FnOnce(&mut Config), sessions_file: Option<std::path::PathBuf>) -> Bridge {
    let fake = FakeTachyon::start().await;
    let mut cfg = Config::default();
    change(&mut cfg);
    let proxy = Proxy::new(fake.client(), AttachmentStore::new(None), Arc::new(cfg), None, None, None, sessions_file);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let served = proxy.clone();
    tokio::spawn(async move { axum::serve(listener, router(served)).await.unwrap() });
    Bridge { fake, proxy, url }
}

async fn bridge() -> Bridge {
    bridge_with(|_| {}, None).await
}

impl Bridge {
    /// One request of a client: the reply message.
    async fn ask(&self, model: &str, messages: &[Value]) -> Value {
        self.ask_with(json!({"model": model, "messages": messages})).await
    }

    async fn ask_with(&self, body: Value) -> Value {
        let http = crate::net::builder().no_proxy().build().unwrap();
        let response = http.post(format!("{}/v1/messages", self.url)).json(&body).send().await.unwrap();
        let message: Value = response.json().await.unwrap();
        self.proxy.tachyon().settle().await;
        message
    }

    /// (session, user message) of every message Tachyon was sent.
    fn sent(&self) -> Vec<(String, String)> {
        let state = self.fake.state();
        state.chats.iter().map(|(session, payload)| (session.clone(), payload["userMessage"].as_str().unwrap().to_string())).collect()
    }

    /// The chats deleted so far, by tab id: those deleted together (a sweep) go in no order.
    fn deleted(&self) -> Vec<String> {
        let mut deleted = self.fake.state().deleted.clone();
        deleted.sort();
        deleted
    }
}

fn user(text: &str) -> Value {
    json!({"role": "user", "content": text})
}

/// The reply as a client sends it back.
fn echo(reply: &Value) -> Value {
    json!({"role": "assistant", "content": reply["content"]})
}

fn result_of(reply: &Value, output: &str) -> Value {
    let call = reply["content"].as_array().unwrap().iter().find(|b| b["type"] == "tool_use").unwrap();
    json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": call["id"], "content": output}]})
}

const TOOLS: &str = r#"[{"name": "Bash", "description": "Run a command", "input_schema": {"type": "object"}}]"#;
const CALL: &str = r#"<tool_call>{"name": "Bash", "arguments": {"command": "ls", "timeout": 5000.0}}</tool_call>"#;

#[tokio::test]
async fn a_conversation_keeps_its_chat_and_sends_only_what_is_new() {
    let b = bridge().await;
    b.fake.script(vec![vec![output("Looking. "), output(CALL)], vec![output("Two files.")], vec![output("Bye.")]]);
    let tools: Value = serde_json::from_str(TOOLS).unwrap();
    let ask = |messages: Vec<Value>| b.ask_with(json!({"model": MODEL, "system": "Be brief.", "tools": tools, "messages": messages}));

    let first = ask(vec![user("list the files")]).await;
    assert_eq!(first["stop_reason"], "tool_use");
    let mut history = vec![user("list the files"), echo(&first), result_of(&first, "a.txt\nb.txt")];
    let second = ask(history.clone()).await;
    history.extend([echo(&second), user("thanks, that is all")]);
    ask(history).await;

    let sent = b.sent();
    assert_eq!(sent.len(), 3);
    assert!(sent.iter().all(|(session, _)| session == "session0"), "{sent:?}");
    assert!(sent[0].1.contains("<system>\nBe brief.\n</system>") && sent[0].1.contains("list the files"));
    // The chat has the rest: only the tool's result goes out, labelled with the tool's name.
    assert!(sent[1].1.starts_with("<user>\n<tool_result id=\"toolu_"), "{}", sent[1].1);
    assert!(sent[1].1.contains("name=\"Bash\">\na.txt\nb.txt\n</tool_result>\n</user>\n\nNow write the assistant's next turn."));
    assert!(sent[1].1.ends_with("it cannot reach the client."));
    assert!(!sent[1].1.contains("Be brief.") && !sent[1].1.contains("list the files") && !sent[1].1.contains("<tools>"));
    assert!(sent[2].1.starts_with("<user>\nthanks, that is all\n</user>"));
    assert!(b.deleted().is_empty());
    assert_eq!(b.proxy.sessions.len(), 1);

    assert_eq!(b.proxy.sessions.clear(), 1);
    b.proxy.tachyon().settle().await;
    assert_eq!(b.deleted(), ["tab0"]);
}

#[tokio::test]
async fn another_history_gets_a_new_chat_with_everything() {
    let b = bridge().await;
    let first = b.ask(MODEL, &[user("one")]).await;
    // The client rewrote the reply (it compacted or edited the conversation).
    b.ask(MODEL, &[user("one"), json!({"role": "assistant", "content": "a summary"}), user("two")]).await;
    // Another system prompt, the same messages.
    b.ask_with(json!({"model": MODEL, "system": "Other.", "messages": [user("one"), echo(&first), user("three")]})).await;
    // Another model.
    b.ask("GPT_6_LUNA", &[user("one"), echo(&first), user("three")]).await;
    let sent = b.sent();
    let sessions: Vec<&str> = sent.iter().map(|(session, _)| session.as_str()).collect();
    assert_eq!(sessions, ["session0", "session1", "session2", "session3"]);
    assert!(sent[1].1.contains("<conversation>\n<user>\none\n</user>\n\n<assistant>\na summary\n</assistant>"));
    assert_eq!(b.proxy.sessions.len(), 4);
    assert!(b.deleted().is_empty());
    // The first chat is still the one its conversation goes on in.
    b.ask(MODEL, &[user("one"), echo(&first), user("four")]).await;
    assert_eq!(b.sent()[4], ("session0".to_string(), "<user>\nfour\n</user>\n\nNow write the assistant's next turn. Output only the content of that turn, without an <assistant> tag.".to_string()));
}

#[tokio::test]
async fn a_reply_the_client_did_not_keep_is_taken_back_out() {
    let b = bridge().await;
    let first = b.ask(MODEL, &[user("one")]).await;
    let history = vec![user("one"), echo(&first), user("two")];
    b.ask(MODEL, &history).await;
    // The same request again (the client lost the reply), then one that goes on from there.
    b.fake.state().busy = 2; // Tachyon is still writing the reply nobody reads
    let again = b.ask(MODEL, &history).await;
    assert_eq!(b.fake.state().taken_back, ["session0"]);
    let mut history = history;
    history.extend([echo(&again), user("three")]);
    b.ask(MODEL, &history).await;
    let sent = b.sent();
    assert!(sent.iter().all(|(session, _)| session == "session0"));
    assert_eq!(sent[1].1, sent[2].1);
    assert!(sent[3].1.starts_with("<user>\nthree\n</user>"));
    assert_eq!(b.fake.state().taken_back.len(), 1);
}

#[tokio::test]
async fn an_interrupted_reply_goes_into_the_next_message() {
    let b = bridge().await;
    let first = b.ask(MODEL, &[user("one")]).await;
    // The client stops reading the second reply after its first words (Esc)...
    b.fake.on_chat(|_, _, _| reply(&[output("Well, "), json!({"type": "agent_session_status", "status": "PROCESSING"})]));
    let http = crate::net::builder().no_proxy().build().unwrap();
    let body = json!({"model": MODEL, "stream": true, "messages": [user("one"), echo(&first), user("two")]});
    let mut response = http.post(format!("{}/v1/messages", b.url)).json(&body).send().await.unwrap();
    let mut seen = String::new();
    while !seen.contains("Well, ") {
        seen.push_str(&String::from_utf8_lossy(&response.chunk().await.unwrap().unwrap()));
    }
    drop(response);
    for _ in 0..200 {
        if b.proxy.sessions.len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // ...and sends what it got of it along with the next message.
    b.fake.on_chat(|_, _, _| reply(&[output("ok")]));
    let partial = json!({"role": "assistant", "content": "Well, "});
    b.ask(MODEL, &[user("one"), echo(&first), user("two"), partial, user("[Request interrupted by user]\nthree")]).await;
    assert_eq!(b.fake.state().taken_back, ["session0"]);
    let sent = b.sent();
    assert_eq!(sent[2].0, "session0");
    assert!(sent[2].1.starts_with("<user>\ntwo\n</user>\n\n<assistant>\nWell, \n</assistant>\n\n<user>\n[Request interrupted by user]\nthree\n</user>"));
}

#[tokio::test]
async fn free_models_and_single_requests_do_not_keep_their_chat() {
    let b = bridge().await;
    b.fake.state().models = vec![
        json!({"aiServiceType": "CLAUDE_HAIKU_5_5", "isAvailableForChat": true, "isFree": true}),
        json!({"aiServiceType": "CLAUDE_OPUS_5_5", "isAvailableForChat": true, "isFree": false}),
    ];
    b.ask("claude-haiku-5-5", &[user("one")]).await;
    assert_eq!(b.deleted(), ["tab0"]);
    // A prefilled reply, a web search: nothing follows them.
    b.ask(MODEL, &[user("one"), json!({"role": "assistant", "content": "The answer is"})]).await;
    b.ask_with(json!({"model": MODEL, "tools": [{"type": "web_search_20250305", "name": "web_search"}], "messages": [user("one")]})).await;
    assert_eq!(b.deleted(), ["tab0", "tab1", "tab2"]);
    assert!(b.proxy.sessions.is_empty());

    let off = bridge_with(|cfg| cfg.tachyon.reuse_sessions = false, None).await;
    let first = off.ask(MODEL, &[user("one")]).await;
    off.ask(MODEL, &[user("one"), echo(&first), user("two")]).await;
    assert_eq!(off.deleted(), ["tab0", "tab1"]);
    assert!(off.sent()[1].1.contains("<conversation>\n<user>\none\n</user>"));
}

#[tokio::test]
async fn a_chat_that_would_pass_the_capacity_is_replaced() {
    let b = bridge().await;
    let capacity = crate::catalog::capacity_bytes("CLAUDE_OPUS_5_5");
    let first = b.ask(MODEL, &[user(&"x".repeat(capacity * 2 / 3))]).await;
    let mut history = vec![user(&"x".repeat(capacity * 2 / 3)), echo(&first), user(&"y".repeat(capacity / 4))];
    let second = b.ask(MODEL, &history).await;
    // The conversation as the client has it still fits; the chat, with room for the turn, would not.
    history.extend([echo(&second), user(&"z".repeat(capacity / 12 - 20_000))]);
    b.ask(MODEL, &history).await;
    let sent = b.sent();
    let sessions: Vec<&str> = sent.iter().map(|(session, _)| session.as_str()).collect();
    assert_eq!(sessions, ["session0", "session0", "session1"]);
    assert!(sent[2].1.contains("<conversation>\n<user>\nxxx"));
    assert_eq!(b.deleted(), ["tab0"]);
    assert_eq!(b.proxy.sessions.len(), 1);
}

#[tokio::test]
async fn the_system_prompt_and_tools_go_ahead_of_a_new_chat() {
    let b = bridge().await;
    let system = format!("You are a careful agent. {}", "Rule. ".repeat(4000));
    let body = |text: &str| json!({"model": MODEL, "system": system, "messages": [user(text)]});
    let first = b.ask_with(body("one")).await;
    assert_eq!(first["content"][0]["text"], "ok");
    b.ask_with(body("another conversation")).await;
    let sent = b.sent();
    let sessions: Vec<&str> = sent.iter().map(|(session, _)| session.as_str()).collect();
    assert_eq!(sessions, ["session0", "session0", "session1", "session1"]);
    // The same first message in both chats (what the cache then holds), the conversation after it.
    assert_eq!(sent[0].1, sent[2].1);
    assert!(sent[0].1.contains("Rule. Rule.") && sent[0].1.ends_with("Reply to this message with exactly: OK"));
    assert!(sent[1].1.starts_with("<conversation>\n<user>\none\n</user>\n</conversation>\n\nNow write"));
    assert!(sent[3].1.starts_with("<conversation>\n<user>\nanother conversation\n</user>"));
    let payloads = b.fake.state().payloads();
    assert_eq!(payloads[0]["reasoningEffort"], "LIGHT");
    assert_eq!(payloads[1]["reasoningEffort"], "HIGH");
    assert_eq!(payloads[0]["toolNamespaces"], payloads[1]["toolNamespaces"]);
    // The conversation goes on in its chat as usual.
    b.ask_with(json!({"model": MODEL, "system": system, "messages": [user("one"), echo(&first), user("two")]})).await;
    assert_eq!(b.sent()[4].0, "session0");

    // Not for a short one, not for other models, not when it is off.
    let short = bridge().await;
    short.ask_with(json!({"model": MODEL, "system": "Short.", "messages": [user("one")]})).await;
    short.ask_with(json!({"model": "GPT_6_LUNA", "system": system, "messages": [user("one")]})).await;
    assert_eq!(short.sent().len(), 2);
    let off = bridge_with(|cfg| cfg.tachyon.shared_prefix = false, None).await;
    off.ask_with(body("one")).await;
    assert_eq!(off.sent().len(), 1);
}

#[tokio::test]
async fn a_native_call_is_answered_in_the_chat_that_is_kept() {
    let b = bridge().await;
    b.fake.script(vec![
        vec![output("Let me look. "), json!({"event_type": "tool_call", "tool_name": "Bash"}), output("The tool is not there.")],
        vec![output(CALL), output(" I guess it prints a.txt")],
        vec![output("Done.")],
    ]);
    let tools: Value = serde_json::from_str(TOOLS).unwrap();
    let first = b.ask_with(json!({"model": MODEL, "tools": tools, "messages": [user("list")]})).await;
    assert_eq!(first["content"][0]["text"], "Let me look. ");
    assert_eq!(first["content"][1]["name"], "Bash");
    b.ask_with(json!({"model": MODEL, "tools": tools, "messages": [user("list"), echo(&first), result_of(&first, "a.txt")]})).await;
    let sent = b.sent();
    assert!(sent.iter().all(|(session, _)| session == "session0"));
    assert!(sent[1].1.starts_with(&NATIVE_CALL_FOLLOW_UP.replace("{name}", "Bash")), "{}", sent[1].1);
    // What the model wrote after its call was not passed on: the next message says so.
    assert!(sent[2].1.starts_with(&format!("{DROPPED_AFTER_CALLS}\n\n<user>\n<tool_result")), "{}", sent[2].1);
    assert!(b.deleted().is_empty());
}

#[tokio::test]
async fn a_kept_chat_that_is_gone_is_replaced_with_the_whole_conversation() {
    let b = bridge().await;
    let first = b.ask(MODEL, &[user("one")]).await;
    b.fake.on_chat(|_, session, _| match session {
        "session0" => ResponseTemplate::new(404).set_body_string(r#"{"message": "AgentSession not found"}"#).into(),
        _ => reply(&[output("ok")]),
    });
    let second = b.ask(MODEL, &[user("one"), echo(&first), user("two")]).await;
    assert_eq!(second["content"][0]["text"], "ok");
    let sent = b.sent();
    assert_eq!(sent[2].0, "session1");
    assert!(sent[2].1.contains("<conversation>\n<user>\none\n</user>\n\n<assistant>\nok\n</assistant>\n\n<user>\ntwo\n</user>\n</conversation>"));
    assert_eq!(b.deleted(), ["tab0"]);
    // And that one is kept from here on.
    b.ask(MODEL, &[user("one"), echo(&first), user("two"), echo(&second), user("three")]).await;
    assert_eq!(b.sent()[3].0, "session1");
}

#[tokio::test]
async fn chats_nobody_continues_are_deleted_and_a_killed_apps_are_found() {
    let dir = temp_dir("sessions");
    let file = dir.join("chat-sessions.json");
    let b = bridge_with(|_| {}, Some(file.clone())).await;
    let first = b.ask(MODEL, &[user("one")]).await;
    b.ask(MODEL, &[user("something else")]).await;
    assert_eq!(read_tab_ids(&file), ["tab0", "tab1"]);

    b.proxy.sessions.sweep();
    assert_eq!(b.proxy.sessions.len(), 2);
    b.proxy.sessions.age(IDLE);
    b.ask(MODEL, &[user("one"), echo(&first), user("two")]).await; // too late: a new chat
    assert_eq!(b.sent()[2].0, "session2");
    assert_eq!(b.deleted(), ["tab0", "tab1"]);
    assert_eq!(read_tab_ids(&file), ["tab2"]);

    // A login in the middle of the run leaves this run's chats alone.
    b.proxy.sessions.delete_leftovers(&b.proxy.tachyon()).await;
    assert_eq!(b.deleted(), ["tab0", "tab1"]);
    // The app is killed: the next start deletes what the file lists (it has no chats yet)...
    let next = Sessions::new(Some(file.clone()));
    next.delete_leftovers(&b.proxy.tachyon()).await;
    assert_eq!(b.deleted(), ["tab0", "tab1", "tab2"]);
    assert!(!file.exists());
    // ...or the watchdog does.
    std::fs::write(&file, r#"["tab9"]"#).unwrap();
    TabList::new(Some(file.clone()), TabList::KEPT).delete_all(&b.proxy.tachyon()).await;
    assert_eq!(b.deleted().last().unwrap(), "tab9");
    assert!(!file.exists());
}

#[tokio::test]
async fn a_turn_in_progress_does_not_keep_its_chat_after_a_clear() {
    let fake = FakeTachyon::start().await;
    let sessions = Sessions::new(None);
    let lease = Lease::new(&sessions, true, true);
    lease.chat(&fake.client(), false).await.unwrap();
    lease.sent(&json!({"userMessage": "hi", "toolNamespaces": ["task"]}), &[]);
    sessions.clear(); // the user logged out meanwhile
    lease.commit("key".into(), false);
    drop(lease);
    assert!(sessions.is_empty());
}

#[tokio::test]
async fn a_chat_is_found_once_and_by_its_newest_state() {
    let fake = FakeTachyon::start().await;
    let tachyon = fake.client();
    let sessions = Sessions::new(None);
    let turn = |lease: Arc<Lease>, key: &'static str| {
        let tachyon = tachyon.clone();
        async move {
            lease.chat(&tachyon, false).await.unwrap();
            lease.sent(&json!({"userMessage": "hello", "toolNamespaces": ["task"]}), &[]);
            lease.replied(10);
            lease.commit(key.into(), false);
        }
    };
    turn(Lease::new(&sessions, true, true), "a").await;
    let keys = ["a".to_string()];
    let (lease, _) = Lease::find(&sessions, &keys, true).unwrap();
    assert!(Lease::find(&sessions, &keys, true).is_none()); // a second request at the same time
    assert_eq!((lease.bytes(), lease.continues(), lease.resumes()), (15, true, false));
    turn(lease, "b").await;
    // By the state before its last turn: that turn is taken back.
    let (lease, n) = Lease::find(&sessions, &["x".to_string(), "a".to_string()], true).unwrap();
    assert_eq!((n, lease.resumes(), lease.bytes()), (1, true, 15));
    drop(lease); // nothing done: it is what it was
    let (lease, _) = Lease::find(&sessions, &["b".to_string()], true).unwrap();
    assert_eq!(lease.bytes(), 30);
    // Its message went out and the turn did not end: only the way back is left.
    lease.chat(&tachyon, false).await.unwrap();
    lease.sent(&json!({"userMessage": "more", "toolNamespaces": ["task", "file"]}), &[]);
    drop(lease);
    assert!(Lease::find(&sessions, &["a".to_string()], true).is_none());
    let (lease, _) = Lease::find(&sessions, &["b".to_string()], true).unwrap();
    assert_eq!((lease.resumes(), lease.bytes()), (true, 30));
    assert_eq!(lease.namespaces(), Some(json!(["task", "file"])));
    lease.chat(&tachyon, false).await.unwrap();
    assert_eq!(fake.state().taken_back, ["session0"]);
    assert!(fake.state().deleted.is_empty());
}

#[tokio::test]
async fn new_chats_with_the_same_head_wait_for_the_first() {
    let sessions = Sessions::new(None);
    let first = sessions.head_turn("head").await.expect("nobody sent it yet");
    let waiting = tokio::spawn({
        let sessions = sessions.clone();
        async move { sessions.head_turn("head").await.is_none() }
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!waiting.is_finished());
    assert!(sessions.head_turn("another").await.is_some());
    first.sent();
    assert!(waiting.await.unwrap()); // cached now: no need to go one by one
}

#[tokio::test]
async fn a_kept_chat_gets_only_the_files_it_does_not_have() {
    use base64::Engine;
    let b = bridge().await;
    let image = |data: &[u8]| {
        let data = base64::engine::general_purpose::STANDARD.encode(data);
        json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}})
    };
    let look = |image: Value, text: &str| json!({"role": "user", "content": [image, {"type": "text", "text": text}]});
    let mut history = vec![look(image(b"\x89PNG\r\n\x1a\none"), "what is this?")];
    let first = b.ask(MODEL, &history).await;
    history.extend([echo(&first), user("and its colour?")]);
    let second = b.ask(MODEL, &history).await;
    history.extend([echo(&second), json!({"role": "user", "content": [image(b"\x89PNG\r\n\x1a\none"), image(b"\x89PNG\r\n\x1a\ntwo"), {"type": "text", "text": "compare"}]})]);
    b.ask(MODEL, &history).await;

    let payloads = b.fake.state().payloads();
    let attached = |n: usize| -> Vec<String> {
        payloads[n]["attachedItems"].as_array().unwrap().iter().map(|item| item["id"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!((attached(0), attached(1), attached(2)), (vec!["file1".to_string()], vec![], vec!["file2".to_string()]));
    // The chat keeps the namespace its first file was read with.
    assert!(payloads.iter().all(|p| p["toolNamespaces"] == json!(["task", "file"])), "{payloads:?}");
    let last = payloads[2]["userMessage"].as_str().unwrap();
    assert!(last.contains("file_id: file1") && last.contains("file_id: file2"));
    assert!(last.ends_with("Only after you have read them, write your reply."));
    assert_eq!(b.fake.state().uploads.len(), 2);
}

#[tokio::test]
async fn the_request_log_says_what_became_of_the_chat() {
    let b = bridge().await;
    let records = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = records.clone();
    b.proxy.observe(Arc::new(move |record| {
        if record.state == crate::requests::State::Done {
            seen.lock().unwrap().push((record.chat.clone().unwrap(), record.prompt_chars, record.sent_chars));
        }
    }));
    let first = b.ask(MODEL, &[user("one")]).await;
    b.ask(MODEL, &[user("one"), echo(&first), user("two")]).await;
    let records = records.lock().unwrap().clone();
    assert_eq!(records[0].0, "first");
    assert_eq!(records[0].1, records[0].2); // everything was sent
    assert_eq!(records[1].0, "continued");
    assert!(records[1].2 < records[1].1 && records[1].2 == b.sent()[1].1.chars().count(), "{records:?}");
}
