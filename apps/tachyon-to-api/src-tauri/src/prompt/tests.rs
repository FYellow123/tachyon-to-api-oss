use super::*;
use serde_json::json;

fn tools() -> Value {
    json!([{
        "name": "Read",
        "description": "Read a file",
        "input_schema": {"type": "object", "properties": {"file_path": {"type": "string"}}},
    }])
}

fn names(prompt: &Prompt) -> Vec<&str> {
    prompt.facts.tool_names.iter().map(String::as_str).collect()
}

fn hi() -> Value {
    json!([{"role": "user", "content": "hi"}])
}

#[test]
fn renders_system_tools_and_history_with_tool_round_trip() {
    let body = json!({
        "system": [{"type": "text", "text": "You are a coding agent."}],
        "tools": tools(),
        "messages": [
            {"role": "user", "content": "show a.py"},
            {"role": "assistant", "content": [
                {"type": "thinking", "thinking": "secret", "signature": "x"},
                {"type": "text", "text": "Reading."},
                {"type": "tool_use", "id": "t1", "name": "Read", "input": {"file_path": "a.py"}},
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "t1", "content": [{"type": "text", "text": "print(1)"}]},
                {"type": "image", "source": {}},
            ]},
        ],
    });
    let prompt = build_prompt(&body);
    let text = &prompt.rendered.text;
    assert_eq!(names(&prompt), ["Read", "tachyon_attach_file"]);
    assert!(text.contains("<system>\nYou are a coding agent.\n</system>"));
    assert!(text.contains("<tool name=\"Read\">"));
    assert!(text.contains(r#"{"name": "Read", "arguments": {"file_path": "a.py"}}"#));
    assert!(text.contains("<tool_result id=\"t1\" name=\"Read\">\nprint(1)\n</tool_result>"));
    assert!(!text.contains("secret"));
    assert!(text.contains("[image omitted"));
    assert!(text.contains("NOT registered with your native function-calling"));
    assert!(text.trim_end().ends_with("it cannot reach the client."));
    // the schema keeps the client's key order
    assert!(text.contains(r#"<input_schema>{"type":"object","properties":{"file_path":{"type":"string"}}}</input_schema>"#));
}

#[test]
fn no_tools_means_no_tool_instructions() {
    let text = build_prompt(&json!({"messages": hi()})).rendered.text;
    assert!(!text.contains("<tools>"));
    assert!(!text.contains("<tool_call>"));
    assert!(text.trim_end().ends_with("without an <assistant> tag."));
}

#[test]
fn tool_choice_and_web_search() {
    let mut all = tools().as_array().unwrap().clone();
    all.push(json!({"type": "web_search_20250305", "name": "web_search"}));
    let body = json!({"tools": all, "tool_choice": {"type": "tool", "name": "Read"}, "messages": hi()});
    let prompt = build_prompt(&body);
    assert!(prompt.facts.web_search);
    assert_eq!(names(&prompt), ["Read", "tachyon_attach_file"]);
    assert!(prompt.rendered.text.contains("you MUST call the tool `Read`"));
    assert!(prompt.rendered.text.contains("built-in web search tool (web_explore"));
    assert_eq!(prompt.facts.required_tool.as_deref(), Some("Read"));
}

#[test]
fn client_web_tools_are_not_the_services_web_search() {
    // Tachyon tells the model its own web search is OFF; without this note the model refused
    // to call Claude Code's WebSearch.
    let text = build_prompt(&json!({"tools": tools(), "messages": hi()})).rendered.text;
    assert!(text.contains("its own web search is OFF"));
    assert!(text.contains("WebSearch and WebFetch"));
}

#[test]
fn web_search_request_from_a_client_tool() {
    // What Claude Code's WebSearch sends: only the server-side web_search tool.
    let body = json!({
        "system": "You are an assistant for performing a web search tool use",
        "tools": [{"type": "web_search_20250305", "name": "web_search", "max_uses": 8,
                   "allowed_domains": ["github.com"], "blocked_domains": ["example.com"]}],
        "messages": [{"role": "user", "content": "Perform a web search for the query: ripgrep"}],
    });
    let prompt = build_prompt(&body);
    assert!(prompt.facts.web_search && prompt.facts.tool_names.is_empty());
    assert!(!prompt.rendered.text.contains("<tools>"));
    assert!(prompt.rendered.text.contains("web_explore, called natively"));
    assert!(prompt.rendered.text.contains("cite the URLs"));
    assert!(prompt.rendered.text.contains("Only use pages from these domains: github.com."));
    assert!(prompt.rendered.text.contains("Never use pages from these domains: example.com."));
}

#[test]
fn prefilled_turn_is_continued() {
    let body = json!({"messages": [{"role": "user", "content": "hi"}, {"role": "assistant", "content": "Hel"}]});
    let text = build_prompt(&body).rendered.text;
    assert!(text.contains("<assistant>\nHel\n</assistant>"));
    assert!(text.trim_end().ends_with(
        "Continue the final <assistant> turn exactly where it stops. Output only the continuation, without \
             repeating what is already there."
    ));
}

#[test]
fn tool_choice_none_hides_tools() {
    let body = json!({"tools": tools(), "tool_choice": {"type": "none"}, "messages": hi()});
    assert!(!build_prompt(&body).rendered.text.contains("<tools>"));
}

#[test]
fn token_estimate() {
    assert_eq!(estimate_tokens(&"abcd".repeat(10)), 10);
    assert_eq!(estimate_tokens("你好"), 2);
}

#[test]
fn says_nothing_about_the_reply_language() {
    // The client's instructions and the chat service decide it (user decision, 2026-11-04);
    // the client's language setting is forwarded as it is.
    let setting = "# Language\nAlways respond in 中文. Use 中文 for all explanations.";
    let body = json!({
        "tools": tools(),
        "messages": [
            {"role": "user", "content": "このファイルを読んで、要約してください"},
            {"role": "system", "content": setting},
        ],
    });
    let text = build_prompt(&body).rendered.text;
    assert!(text.contains(setting));
    let bridge = text.replace(setting, "").to_lowercase();
    for word in ["language", "japanese", "chinese", "english"] {
        assert!(!bridge.contains(word), "the bridge's own text mentions {word:?}");
    }
}

#[test]
fn anthropic_defined_tools_tool_choice_and_json() {
    let body = json!({
        "tools": [
            {"type": "bash_20250124", "name": "bash"},
            {"type": "text_editor_20250728", "name": "str_replace_based_edit_tool"},
            {"type": "memory_20250818", "name": "memory"},
            {"type": "computer_20251124", "name": "computer"},
            {"type": "code_execution_20260521", "name": "code_execution"},
        ],
        "tool_choice": {"type": "any"},
        "output_config": {"format": {"type": "json_schema", "schema": {"type": "object"}}},
        "messages": hi(),
    });
    let prompt = build_prompt(&body);
    assert_eq!(names(&prompt), ["bash", "memory", "str_replace_based_edit_tool", "tachyon_attach_file"]);
    assert_eq!(prompt.facts.unsupported_tools, ["computer_20251124", "code_execution_20260521"]);
    assert!(prompt.facts.required_tool.as_deref() == Some("*") && prompt.facts.json_output);
    assert!(prompt.rendered.text.contains("\"insert_text\"") && prompt.rendered.text.contains("\"restart\""));
    assert!(prompt.rendered.text.contains(r#"<json_schema>{"type":"object"}</json_schema>"#));
    let memory = prompt.rendered.text.split("<tool name=\"memory\">").nth(1).unwrap();
    let schema = memory.split("<input_schema>").nth(1).unwrap().split("</input_schema>").next().unwrap();
    let schema: Value = serde_json::from_str(schema).unwrap();
    assert!(schema["properties"]["command"]["enum"].as_array().unwrap().contains(&json!("rename")));
    let keys: Vec<&String> = schema["properties"].as_object().unwrap().keys().collect();
    assert_eq!((keys[0], keys[1], keys[keys.len() - 1]), (&"command".into(), &"path".into(), &"new_path".into()));
}

#[test]
fn json_is_extracted() {
    assert_eq!(extract_json("Sure!\n```json\n{\"a\": [1, 2]}\n```\nHope that helps."), "{\"a\": [1, 2]}");
    assert_eq!(extract_json("no json here"), "no json here");
    assert_eq!(extract_json("[1, {\"a\": 2}] trailing"), "[1, {\"a\": 2}]");
    assert_eq!(extract_json("{broken [3]"), "[3]");
}

#[test]
fn apply_attachments_keeps_most_recent_within_limit() {
    let a = |i: usize| Attachment { file_id: format!("f{i}"), name: format!("n{i}"), mime: "image/png".into() };
    let text = "[[tachyon-attachment:0]] [[tachyon-attachment:1]] [[tachyon-attachment:2]] [[tachyon-attachment:3]] [[tachyon-attachment:9]]";
    let (out, kept) = apply_attachments(text, &[Ok(a(0)), Err("boom".into()), Ok(a(1)), Ok(a(2))], 2);
    let ids: Vec<&str> = kept.iter().map(|k| k.file_id.as_str()).collect();
    assert_eq!(ids, ["f1", "f2"]);
    assert!(out.contains("Tachyon allows at most 2"));
    assert!(out.contains("could not be attached: boom"));
    assert!(out.contains("Attached file \"n2\" (file_id: f2)"));
    assert!(out.ends_with("[[tachyon-attachment:9]]")); // not one of ours: left alone
}

#[test]
fn dumps_matches_python_spacing() {
    assert_eq!(dumps(&json!({"a": [1, 2], "b": {"c": "ü"}})), r#"{"a": [1, 2], "b": {"c": "ü"}}"#);
}
