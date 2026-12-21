use super::*;
use crate::attachments::MARKER;
use crate::json::str_of;
use crate::prompt::{CONTINUE_AFTER_BRIDGE, DROPPED_AFTER_CALLS, INVALID_CALL, TOOL_CHOICE_CORRECTION, TRUNCATED_CALL};
use crate::server::sse::collect;
use crate::server::test_support::*;
use crate::server::translate::translate;
use crate::testing::{output, temp_dir, FakeTachyon};
use serde_json::{json, Value};
use std::path::Path;

// --- turns the bridge repairs or reshapes ---

const GOOD: &str = r#"<tool_call>{"name": "Write", "arguments": {"file_path": "a", "content": "ok"}}</tool_call>"#;
const BROKEN: &str = r#"<tool_call>{"name": "Write", "arguments": {"content": "say "hi""}}</tool_call>"#;

/// Translate the first segment; resumed segments come from the fake's chat script.
async fn bridged(fake: &FakeTachyon, first: &[&str], plan: Plan) -> Value {
    let proxy = proxy_for(fake);
    let message = collect(translate(outputs(first), plan.into(), Some(proxy.clone()))).await.unwrap();
    proxy.tachyon().settle().await;
    message
}

#[tokio::test]
async fn broken_call_is_answered_with_an_error_and_the_turn_resumes() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output(GOOD)]]);
    let msg = bridged(&fake, &["Writing it. ", BROKEN, " guessed result"], plan()).await;
    assert_eq!(kinds(&msg), ["text", "tool_use"]);
    assert_eq!(msg["content"][0]["text"], "Writing it. "); // the broken block never reaches the client
    assert_eq!(msg["content"][1]["input"], json!({"file_path": "a", "content": "ok"}));
    assert_eq!(msg["stop_reason"], "tool_use");
    // The chat has the model's own message: only the error and how to go on are sent.
    let resumed = &fake.state().user_messages()[0];
    assert!(resumed.starts_with("<tool_result status=\"error\">"), "{resumed}");
    assert!(resumed.contains(INVALID_CALL) && resumed.contains(CONTINUE_AFTER_BRIDGE) && !resumed.contains(BROKEN));
    assert!(resumed.contains(DROPPED_AFTER_CALLS)); // " guessed result"
}

#[tokio::test]
async fn cut_off_call_asks_for_smaller_steps() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output(GOOD)]]);
    bridged(&fake, &[r#"<tool_call>{"name": "Write", "arguments": {"content": "line 1\nli"#], plan()).await;
    assert!(fake.state().user_messages()[0].contains(TRUNCATED_CALL));
}

#[tokio::test]
async fn the_turn_resumes_in_its_chat_without_repeating_it() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output(GOOD)]]);
    let long = format!(r#"<tool_call>{{"name": "Write", "arguments": {{"content": "{}"#, "x".repeat(5000));
    bridged(&fake, &[&long], plan()).await;
    let resumed = &fake.state().user_messages()[0];
    assert!(resumed.len() < 1500 && !resumed.contains("xxxx") && !resumed.contains(DROPPED_AFTER_CALLS), "{resumed}");
}

#[tokio::test]
async fn broken_call_without_bridge_is_shown_as_text() {
    let msg = collect(translate(outputs(&[BROKEN]), plan().into(), None)).await.unwrap();
    assert_eq!(msg["content"], json!([{"type": "text", "text": BROKEN}]));
}

#[tokio::test]
async fn unmet_tool_choice_is_requested_once() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output("Still just talking.")]]);
    let mut p = plan();
    p.prompt.required_tool = Some("Calc".into());
    let msg = bridged(&fake, &["I think the answer is 4."], p).await;
    assert_eq!(msg["stop_reason"], "end_turn"); // second miss: give up instead of looping
    let messages = fake.state().user_messages();
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains(&TOOL_CHOICE_CORRECTION.replace("{what}", "the tool `Calc`")));
}

#[tokio::test]
async fn met_tool_choice_does_not_resume() {
    let fake = FakeTachyon::start().await;
    let mut p = plan();
    p.prompt.required_tool = Some("*".into());
    let msg = bridged(&fake, &[GOOD], p).await;
    assert_eq!(msg["stop_reason"], "tool_use");
    assert!(fake.state().chats.is_empty());
}

#[tokio::test]
async fn stop_sequence_cuts_the_reply() {
    let p = Plan { stop_sequences: vec!["\n\nHuman:".into()], ..plan() };
    let msg = collect(translate(outputs(&["Answer: 4\n\nHu", "man: next question", GOOD]), p.into(), None)).await.unwrap();
    assert_eq!(msg["content"], json!([{"type": "text", "text": "Answer: 4"}]));
    assert_eq!(msg["stop_reason"], "stop_sequence");
    assert_eq!(msg["stop_sequence"], "\n\nHuman:");
}

#[tokio::test]
async fn json_reply_is_extracted() {
    let mut p = plan();
    p.prompt.json_output = true;
    let msg = collect(translate(outputs(&["Sure!\n```json\n{\"a\": [1, ", "2]}\n```\nHope that helps."]), p.into(), None)).await.unwrap();
    assert_eq!(msg["content"], json!([{"type": "text", "text": "{\"a\": [1, 2]}"}]));
}

#[tokio::test]
async fn json_mode_text_before_a_tool_call_is_kept_as_is() {
    let mut p = plan();
    p.prompt.json_output = true;
    let msg = collect(translate(outputs(&["Let me check. ", GOOD]), p.into(), None)).await.unwrap();
    assert_eq!(kinds(&msg), ["text", "tool_use"]);
    assert_eq!(msg["content"][0]["text"], "Let me check. ");
}

// --- bridge-side attach and read_media ---

fn attach_call(path: &Path) -> String {
    let call = json!({"name": "tachyon_attach_file", "arguments": {"path": path.display().to_string()}});
    format!("<tool_call>{call}</tool_call>")
}

#[tokio::test]
async fn attach_call_is_run_by_bridge_and_turn_resumes() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output("The spec says X.")]]);
    let dir = temp_dir("attach");
    let spec = dir.join("spec.docx");
    std::fs::write(&spec, b"PK..").unwrap();
    let msg = bridged(&fake, &[&format!("Let me attach it. {} guessed", attach_call(&spec))], plan()).await;
    let text: String = msg["content"].as_array().unwrap().iter().map(|b| str_of(&b["text"])).collect();
    assert!(text.starts_with("Let me attach it."));
    assert!(text.contains(&format!("{MARKER}{}", spec.display())));
    assert!(text.ends_with("The spec says X."));
    assert!(!text.contains("guessed"));
    assert_eq!(msg["stop_reason"], "end_turn");
    let state = fake.state();
    let resumed = &state.chats[0].1;
    assert!(resumed["userMessage"].as_str().unwrap().contains("tachyon_attach_file"));
    assert!(resumed["userMessage"].as_str().unwrap().contains("file_id: file1"));
    assert_eq!(resumed["attachedItems"][0]["id"], "file1");
    assert!(resumed["toolNamespaces"].as_array().unwrap().contains(&json!("file")));
}

#[tokio::test]
async fn read_media_written_as_text_is_answered_by_bridge_not_client() {
    let fake = FakeTachyon::start().await;
    fake.script(vec![vec![output("It is red.")]]);
    let bad = r#"<tool_call>{"name": "read_media", "arguments": {"file_id": "x"}}</tool_call>"#;
    let msg = bridged(&fake, &[&format!("Checking. {bad}")], plan()).await;
    assert_eq!(kinds(&msg), ["text"]); // no tool_use sent to the client
    assert_eq!(msg["content"][0]["text"], "Checking. It is red.");
    assert!(fake.state().user_messages()[0].contains("name=\"read_media\" status=\"error\""));
}

#[tokio::test]
async fn attach_with_client_tool_call_ends_turn_with_marker() {
    let fake = FakeTachyon::start().await;
    let dir = temp_dir("attach-client");
    let spec = dir.join("spec.docx");
    std::fs::write(&spec, b"PK..").unwrap();
    let client = r#"<tool_call>{"name": "Bash", "arguments": {"command": "ls"}}</tool_call>"#;
    let msg = bridged(&fake, &[&format!("{client}{}", attach_call(&spec))], plan()).await;
    assert_eq!(kinds(&msg), ["tool_use", "text"]);
    assert!(str_of(&msg["content"][1]["text"]).contains(MARKER));
    assert_eq!(msg["stop_reason"], "tool_use");
    assert!(fake.state().chats.is_empty()); // no resume: the client has to run Bash first
}
