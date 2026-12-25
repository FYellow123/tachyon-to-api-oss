use super::*;
use crate::server::test_support::*;
use crate::testing::{events as reply, output, FakeTachyon};
use wiremock::ResponseTemplate;

async fn chat(fake: &FakeTachyon, plan: Plan) -> Result<Vec<Value>, TachyonError> {
    chat_with(fake, plan, message()).await
}

async fn chat_with(fake: &FakeTachyon, plan: Plan, message: Message) -> Result<Vec<Value>, TachyonError> {
    let proxy = proxy_for(fake);
    let events: Vec<Result<Value, TachyonError>> = chat_events(proxy.clone(), plan.into(), message).collect().await;
    proxy.tachyon().settle().await;
    events.into_iter().collect()
}

fn client_tools_plan() -> Plan {
    let mut p = plan();
    p.prompt.tool_names = ["read".to_string(), "bash".to_string()].into();
    p
}

fn contents(events: &[Value]) -> Vec<&str> {
    events.iter().map(|e| str_of(&e["content"])).collect()
}

#[tokio::test]
async fn native_call_to_client_tool_aborts_and_retries_once() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![
        vec![output("Let me read."), json!({"event_type": "tool_call", "tool_name": "Read"}), output("never forwarded")],
        vec![output("<tool_call>...</tool_call>")],
    ]);
    let events = chat(&fake, client_tools_plan()).await.unwrap();
    assert_eq!(contents(&events), ["Let me read.", "<tool_call>...</tool_call>"]);
    let state = fake.state();
    let messages = state.user_messages();
    assert_eq!(messages.len(), 2);
    assert!(messages[1].starts_with("P\n\nNote from the bridge") && messages[1].contains("`Read`"));
    assert_eq!(state.deleted, ["tab0", "tab1"]);
    let looked: Vec<&str> = state.looked_up.iter().map(|(s, _)| s.as_str()).collect();
    assert_eq!(looked, ["session1"]); // not for the aborted attempt
}

#[tokio::test]
async fn tachyon_own_tools_do_not_trigger_retry() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![json!({"event_type": "tool_call", "tool_name": "explore"}), output("ok")]]);
    let events = chat(&fake, client_tools_plan()).await.unwrap();
    assert_eq!(fake.state().chats.len(), 1);
    assert_eq!(events.last().unwrap()["content"], "ok");
}

#[tokio::test]
async fn second_attempt_is_not_retried_again() {
    let fake = FakeTachyon::start().await;
    let bad = vec![json!({"event_type": "tool_call", "tool_name": "bash"}), output("x")];
    fake.script(vec![bad.clone(), bad.clone()]);
    let events = chat(&fake, client_tools_plan()).await.unwrap();
    assert_eq!(fake.state().chats.len(), 2);
    assert_eq!(events, bad); // second attempt streams through untouched
}

/// Answers 422 for efforts not in `accepts`, like Tachyon does for invalid values.
fn rejecting(fake: &FakeTachyon, accepts: &'static [&'static str]) {
    fake.on_chat(move |_, _, payload| match payload["reasoningEffort"].as_str() {
        Some(effort) if !accepts.contains(&effort) => {
            ResponseTemplate::new(422).set_body_string(r#"{"message": "Failed to create chat message"}"#).into()
        }
        effort => reply(&[output(&format!("ok:{}", effort.unwrap_or("None")))]),
    });
}

fn plan_for(model: &str) -> Plan {
    Plan { model: model.into(), ..plan() }
}

fn message_at(effort: &str) -> Message {
    let mut m = message();
    m.payload["reasoningEffort"] = json!(effort);
    m
}

#[tokio::test]
async fn rejected_effort_steps_down_and_is_remembered() {
    let fake = FakeTachyon::start().await;
    rejecting(&fake, &["MEDIUM"]);
    let proxy = proxy_for(&fake);
    let events: Vec<Value> = chat_events(proxy.clone(), plan_for("NEW_MODEL").into(), message_at("MAX")).map(Result::unwrap).collect().await;
    proxy.tachyon().settle().await;
    let tried: Vec<Value> = fake.state().payloads().iter().map(|p| p["reasoningEffort"].clone()).collect();
    assert_eq!(tried, [json!("MAX"), json!("VERY_HIGH"), json!("HIGH"), json!("MEDIUM")]);
    assert_eq!(events, [output("ok:MEDIUM")]);
    assert_eq!(fake.state().deleted, ["tab0"]); // a rejected message leaves the chat as it was
    assert_eq!(proxy.cap_effort("NEW_MODEL", Some("MAX")), Some("MEDIUM"));
    assert_eq!(proxy.cap_effort("NEW_MODEL", Some("LIGHT")), Some("LIGHT"));
    assert_eq!(proxy.cap_effort("OTHER", Some("MAX")), Some("MAX"));
}

#[tokio::test]
async fn effort_rejected_everywhere_ends_without_effort() {
    let fake = FakeTachyon::start().await;
    rejecting(&fake, &[]);
    let proxy = proxy_for(&fake);
    let events: Vec<Value> = chat_events(proxy.clone(), plan_for("NEW_MODEL").into(), message_at("LIGHT")).map(Result::unwrap).collect().await;
    let tried: Vec<Value> = fake.state().payloads().iter().map(|p| p["reasoningEffort"].clone()).collect();
    assert_eq!(tried, [json!("LIGHT"), Value::Null]);
    assert_eq!(events[0]["content"], "ok:None");
    assert_eq!(proxy.cap_effort("NEW_MODEL", Some("HIGH")), None);
}

#[tokio::test]
async fn a_422_that_no_effort_cures_is_not_remembered() {
    let fake = FakeTachyon::start().await;
    fake.on_chat(|_, _, _| ResponseTemplate::new(422).set_body_string(r#"{"message": "Failed to create chat message"}"#).into());
    let proxy = proxy_for(&fake);
    let events: Vec<Result<Value, TachyonError>> = chat_events(proxy.clone(), plan_for("NEW_MODEL").into(), message_at("MEDIUM")).collect().await;
    assert_eq!(events.last().unwrap().as_ref().unwrap_err().status, 422);
    assert_eq!(fake.state().chats.len(), 3); // MEDIUM, LIGHT, no effort
    // It was not about the effort: the model's next request has its own again.
    assert_eq!(proxy.cap_effort("NEW_MODEL", Some("MAX")), Some("MAX"));
}

#[tokio::test]
async fn non_422_errors_are_not_retried() {
    let fake = FakeTachyon::start().await;
    fake.on_chat(|_, _, _| ResponseTemplate::new(403).set_body_string(r#"{"message": "forbidden"}"#).into());
    let error = chat_with(&fake, plan_for("M"), message_at("HIGH")).await.unwrap_err();
    assert_eq!(error.status, 403);
    assert_eq!(fake.state().chats.len(), 1);
}

#[tokio::test]
async fn web_search_request_ends_with_the_pages_used() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output("answer")]]);
    fake.state().stored = Some(("answer".into(), vec![("https://a.example".into(), "A".into())]));
    let events = chat(&fake, web_plan()).await.unwrap();
    assert_eq!(
        events,
        [output("answer"), json!({"event_type": "web_references", "references": [{"url": "https://a.example", "title": "A"}]})]
    );
    let state = fake.state();
    assert_eq!(state.looked_up, [("session0".to_string(), vec![])]); // before the chat was deleted
    assert_eq!(state.deleted, ["tab0"]);
}

#[tokio::test]
async fn pages_are_only_sent_for_web_search_requests() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output("answer")]]);
    fake.state().stored = Some(("answer".into(), vec![("https://a.example".into(), "A".into())]));
    assert_eq!(chat(&fake, plan()).await.unwrap(), [output("answer")]);
}

#[tokio::test]
async fn output_the_stream_dropped_is_sent_from_the_stored_reply() {
    // Tachyon's stream holds back everything from "< " until a ">", and drops it if none follows.
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![
        json!({"event_type": "initialized", "agent_session_message_id": "m"}),
        output("for (int i = 0; "),
        output("i "),
    ]]);
    fake.state().stored = Some(("for (int i = 0; i < 3; i++)\nrest".into(), vec![]));
    let events = chat(&fake, plan()).await.unwrap();
    assert_eq!(events.last().unwrap(), &output("< 3; i++)\nrest"));
    assert_eq!(fake.state().looked_up, [("session0".to_string(), vec![])]);
}

#[tokio::test]
async fn stored_reply_that_does_not_extend_the_stream_is_ignored() {
    for stored in [Some("answer"), Some("ans"), Some("different and longer"), None] {
        let fake = FakeTachyon::start().await;
        fake.script(vec![vec![output("answer")]]);
        fake.state().stored = stored.map(|s| (s.to_string(), vec![]));
        assert_eq!(chat(&fake, plan()).await.unwrap(), [output("answer")]);
    }
}

#[tokio::test]
async fn unusable_pooled_chat_is_replaced_by_a_fresh_one() {
    // The first (pre-created) chat was deleted elsewhere: sending to it fails with 404.
    let fake = FakeTachyon::start().await;
    fake.on_chat(|_, session, _| match session {
        "session0" => ResponseTemplate::new(404).set_body_string(r#"{"message": "Failed to create chat message"}"#).into(),
        _ => reply(&[output("ok")]),
    });
    let events = chat(&fake, plan()).await.unwrap();
    assert_eq!(contents(&events), ["ok"]);
    assert_eq!(fake.state().deleted, ["tab0", "tab1"]);
}

#[tokio::test]
async fn dropping_a_chat_deletes_it() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output("a"), output("b")]]);
    let proxy = proxy_for(&fake);
    let mut events = chat_events(proxy.clone(), plan().into(), message());
    assert_eq!(events.next().await.unwrap().unwrap(), output("a"));
    drop(events);
    proxy.tachyon().settle().await;
    assert_eq!(fake.state().deleted, ["tab0"]);
}
