use super::*;
use super::socket::http_url;
use crate::testing::{output, status, ChatReply, FakeTachyon};
use futures_util::StreamExt;
use wiremock::ResponseTemplate;

async fn events_of(fake: &FakeTachyon) -> Result<Vec<Value>, TachyonError> {
    let client = fake.client();
    let (_, session) = client.create_session(true).await?;
    let events = client.stream_chat(&session, &json!({"userMessage": "hi"})).await?;
    events.collect::<Vec<_>>().await.into_iter().collect()
}

#[tokio::test]
async fn events_arrive_until_the_message_is_finished() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![
        json!({"event_type": "initialized"}),
        json!({"event_type": "thinking", "content": "hmm", "tool_name": null, "correlation_id": "c"}),
        output("hi"),
        json!({"event_type": "tool_call", "tool_name": "explore", "tool_arguments": {"input": "x"}}),
        output("!"),
    ]]);
    let events = events_of(&fake).await.unwrap();
    let kinds: Vec<&str> = events.iter().map(|e| str_of(&e["event_type"])).collect();
    assert_eq!(kinds, ["initialized", "thinking", "output", "tool_call", "output"]);
    // As the SSE route sent them: without the Web PubSub fields.
    assert_eq!(events[1], json!({"event_type": "thinking", "content": "hmm"}));
    assert_eq!(events[2], output("hi"));
    assert_eq!(events[3]["tool_arguments"], json!({"input": "x"}));
    let state = fake.state();
    assert_eq!(state.chats, [("session0".to_string(), json!({"userMessage": "hi"}))]);
}

#[tokio::test]
async fn a_failed_message_ends_with_an_error_event() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output("a"), status(FAILED)]]);
    let events = events_of(&fake).await.unwrap();
    assert_eq!(events.last().unwrap(), &json!({"event_type": "error"}));
    // Not twice when Tachyon sent its own error event.
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![json!({"event_type": "error", "error_code": "EMPTY_OUTPUT"}), status(FAILED)]]);
    let events = events_of(&fake).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["error_code"], "EMPTY_OUTPUT");
}

#[tokio::test]
async fn events_of_other_messages_and_resent_ones_are_skipped() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![
        output("a"),
        json!({"event_type": "output", "content": "other", "agent_session_message_id": "elsewhere"}),
        output("b"),
    ]]);
    fake.state().resend = true; // every message twice, with the same sequence id
    let events = events_of(&fake).await.unwrap();
    let contents: Vec<&str> = events.iter().map(|e| str_of(&e["content"])).collect();
    assert_eq!(contents, ["a", "b"]);
}

#[tokio::test]
async fn a_lost_connection_waits_for_the_stored_message() {
    let fake = FakeTachyon::start().await;
    fake.on_chat(|_, _, _| ChatReply::Lost(vec![output("par")]));
    fake.state().stored = Some(("partial and more".into(), vec![]));
    fake.state().pending_polls = 2; // still running for two lookups
    let events = events_of(&fake).await.unwrap();
    assert_eq!(events, [output("par")]);
    assert_eq!(fake.state().looked_up.len(), 3);

    // Failed meanwhile: an error event.
    let fake = FakeTachyon::start().await;
    fake.on_chat(|_, _, _| ChatReply::Lost(vec![]));
    fake.state().stored = Some(("".into(), vec![]));
    fake.state().stored_status = FAILED;
    assert_eq!(events_of(&fake).await.unwrap(), [json!({"event_type": "error"})]);
}

#[tokio::test]
async fn http_errors_of_the_message_request_are_reported() {
    let fake = FakeTachyon::start().await;
    fake.on_chat(|_, _, _| {
        ResponseTemplate::new(403).set_body_string(r#"{"message": "Forbidden", "errorCode": "CREDIT_EXHAUSTED"}"#).into()
    });
    let error = events_of(&fake).await.unwrap_err();
    assert_eq!(error.status, 403);
    assert_eq!(error.message, "Forbidden (errorCode=CREDIT_EXHAUSTED)");
}

#[tokio::test]
async fn without_a_connection_the_reply_is_read_when_done() {
    let fake = FakeTachyon::start().await;
    fake.state().subscribe_url = Some(format!("{}/not-a-socket", fake.uri()));
    fake.state().stored = Some(("answer".into(), vec![]));
    fake.state().pending_polls = 1;
    assert_eq!(events_of(&fake).await.unwrap(), [output("answer")]);
    assert_eq!(fake.state().chats.len(), 1, "sent all the same");
    assert_eq!(fake.state().looked_up.len(), 2);
}

#[tokio::test]
async fn connection_errors_do_not_show_the_access_token() {
    // Hangs up on every connection (a closed port would be slow on Windows, and retried).
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { while let Ok((socket, _)) = listener.accept().await { drop(socket) } });
    let fake = FakeTachyon::start().await;
    let error = fake.client().open_socket(&format!("ws://{address}/client?access_token=SECRET")).await.err().unwrap();
    assert!(error.message.starts_with("Tachyon's reply events: cannot connect"), "{}", error.message);
    assert!(!error.message.contains("SECRET"), "{}", error.message);
}

#[test]
fn a_stored_message_becomes_its_events() {
    let message = json!({
        "agentMessageStatus": "FAILED",
        "agentMessageContents": [
            {"generationStep": "THINKING", "text": "hmm"},
            {"generationStep": "TOOL_CALL", "toolName": "web_explore", "toolArguments": "{\"input\": \"x\"}"},
            {"generationStep": "TOOL_RESULT", "toolResult": "…"},
            {"generationStep": "OUTPUT", "text": "a < b", "citations": null},
        ],
    });
    assert_eq!(
        stored_message_events(&message),
        [
            json!({"event_type": "thinking", "content": "hmm"}),
            json!({"event_type": "tool_call", "tool_name": "web_explore", "tool_arguments": {"input": "x"}}),
            output("a < b"),
            json!({"event_type": "error"}),
        ]
    );
    let message = json!({"agentMessageStatus": "FINISHED", "agentMessageContents": [{"generationStep": "ERROR", "errorCode": "EMPTY_OUTPUT"}]});
    assert_eq!(stored_message_events(&message), [json!({"event_type": "error", "error_code": "EMPTY_OUTPUT"})]);
}

#[tokio::test]
async fn stored_reply_joins_the_output_and_lists_web_pages() {
    use super::super::test_support::{client_for, server as fake_server};
    let message = json!({
        "agentMessageContents": [
            {"generationStep": "THINKING", "text": "hmm"},
            {"generationStep": "OUTPUT", "text": "a < b"},
            {"generationStep": "TOOL_CALL", "toolName": "web_explore"},
            {"generationStep": "OUTPUT", "text": " END"},
        ],
        "references": [
            {"type": "web", "id": "https://a.example", "displayTitle": "A"},
            {"type": "web", "id": "https://a.example", "displayTitle": "A again"},
            {"type": "file", "id": "f1"},
        ],
    });
    let server = fake_server(move |request| {
        assert!(request.url.path().ends_with("/agent-sessions/s1/messages"));
        ResponseTemplate::new(200).set_body_json(json!({"messages": [message.clone()]}))
    })
    .await;
    let (client, _) = client_for(&server.uri(), "sid=old", None);
    let page = WebPage { url: "https://a.example".into(), title: "A".into() };
    assert_eq!(client.stored_reply("s1").await, Some(("a < b END".into(), vec![page])));

    let server = fake_server(|_| ResponseTemplate::new(200).set_body_json(json!({"messages": []}))).await;
    let (client, _) = client_for(&server.uri(), "sid=old", None);
    assert_eq!(client.stored_reply("s1").await, Some((String::new(), vec![])));

    let server = fake_server(|_| ResponseTemplate::new(500)).await;
    let (client, _) = client_for(&server.uri(), "sid=old", None);
    assert_eq!(client.stored_reply("s1").await, None);
}

#[test]
fn socket_addresses_become_http_ones() {
    assert_eq!(http_url("wss://x.webpubsub.azure.com/client/hubs/h?access_token=t"), "https://x.webpubsub.azure.com/client/hubs/h?access_token=t");
    assert_eq!(http_url("ws://127.0.0.1:1/c"), "http://127.0.0.1:1/c");
    assert_eq!(http_url("https://a/b"), "https://a/b");
}
