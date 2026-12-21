use super::*;
use crate::server::test_support::*;
use crate::testing::output;

#[tokio::test]
async fn text_reply() {
    let msg = run(vec![json!({"event_type": "initialized", "agent_session_message_id": "m"}), output("Hel"), output("lo")], plan()).await;
    assert_eq!(msg["content"], json!([{"type": "text", "text": "Hello"}]));
    assert_eq!(msg["stop_reason"], "end_turn");
    assert_eq!(msg["model"], "claude-opus-5-5");
}

#[tokio::test]
async fn tool_call_and_trailing_text_is_dropped() {
    let msg = run(
        vec![
            output("\nChecking.\n<tool_call>\n"),
            output("{\"name\": \"Bash\", \"arguments\": {\"command\": \"ls\"}}\n</tool_call>\n"),
            output("Result: file.txt"),
        ],
        plan(),
    )
    .await;
    assert_eq!(kinds(&msg), ["text", "tool_use"]);
    assert_eq!(msg["content"][0]["text"], "\nChecking.\n");
    assert_eq!(msg["content"][1]["name"], "Bash");
    assert_eq!(msg["content"][1]["input"], json!({"command": "ls"}));
    assert!(str_of(&msg["content"][1]["id"]).starts_with("toolu_"));
    assert_eq!(msg["stop_reason"], "tool_use");
}

#[tokio::test]
async fn a_call_without_arguments_is_repaired_and_runs_once() {
    let bare = r#"<tool_call>{"name": "shell", "command": "ls", "timeout": 5}</tool_call>"#;
    let right = r#"<tool_call>{"name": "shell", "arguments": {"timeout": 5, "command": "ls"}}</tool_call>"#;
    let other = r#"<tool_call>{"name": "shell", "arguments": {"command": "pwd"}}</tool_call>"#;
    let msg = run(vec![output(bare), output("\n\nWait, the format needs arguments.\n\n"), output(right), output(other)], plan()).await;
    assert_eq!(kinds(&msg), ["tool_use", "tool_use"]);
    assert_eq!(msg["content"][0]["input"], json!({"command": "ls", "timeout": 5}));
    assert_eq!(msg["content"][1]["input"], json!({"command": "pwd"}));
    // Two calls alike in the right form are what the model wants.
    let msg = run(vec![output(right), output(right)], plan()).await;
    assert_eq!(kinds(&msg), ["tool_use", "tool_use"]);
}

#[tokio::test]
async fn whitespace_before_tool_call_creates_no_text_block() {
    let msg = run(vec![output("\n\n<tool_call>{\"name\": \"A\", \"arguments\": {}}</tool_call>")], plan()).await;
    assert_eq!(kinds(&msg), ["tool_use"]);
}

#[tokio::test]
async fn thinking_shown_only_when_requested() {
    let events = vec![json!({"event_type": "thinking", "content": "hmm"}), output("ok")];
    let hidden = run(events.clone(), plan()).await;
    assert_eq!(kinds(&hidden), ["text"]);
    let shown = run(events, Plan { show_thinking: true, ..plan() }).await;
    assert_eq!(shown["content"][0], json!({"type": "thinking", "thinking": "hmm", "signature": "tachyon-proxy"}));
    assert_eq!(shown["content"][1], json!({"type": "text", "text": "ok"}));
}

#[tokio::test]
async fn empty_output_still_has_a_block() {
    let msg = run(vec![json!({"event_type": "initialized", "agent_session_message_id": "m"})], plan()).await;
    assert_eq!(msg["content"], json!([{"type": "text", "text": ""}]));
}

fn web_events() -> Vec<Value> {
    vec![
        json!({"event_type": "tool_call", "tool_name": "web_explore", "tool_arguments": {"input": "ripgrep latest release"}}),
        output("15.2.0 (https://github.com/burntsushi/ripgrep/releases)"),
        json!({"event_type": "web_references", "references": [
            {"url": "https://github.com/burntsushi/ripgrep/releases", "title": "Releases"},
        ]}),
    ]
}

#[tokio::test]
async fn web_search_becomes_server_tool_blocks() {
    let msg = run(web_events(), web_plan()).await;
    let content = msg["content"].as_array().unwrap();
    assert_eq!(content[0], json!({"type": "text", "text": "15.2.0 (https://github.com/burntsushi/ripgrep/releases)"}));
    let (used, result) = (&content[1], &content[2]);
    assert!(used["type"] == "server_tool_use" && used["name"] == "web_search");
    assert_eq!(used["input"], json!({"query": "ripgrep latest release"}));
    assert!(str_of(&used["id"]).starts_with("srvtoolu_"));
    assert_eq!(
        *result,
        json!({
            "type": "web_search_tool_result",
            "tool_use_id": used["id"],
            "content": [{"type": "web_search_result", "url": "https://github.com/burntsushi/ripgrep/releases",
                         "title": "Releases", "encrypted_content": "", "page_age": null}],
        })
    );
    assert_eq!(msg["stop_reason"], "end_turn");
}

#[tokio::test]
async fn web_search_blocks_only_for_web_search_requests() {
    assert_eq!(kinds(&run(web_events(), plan()).await), ["text"]);
}
