use super::*;
use serde_json::json;

fn tool(name: &str, input: Value) -> Item {
    Item::Tool(Call { name: name.into(), input, bare: false })
}

fn text(value: &str) -> Item {
    Item::Text(value.into())
}

/// Parse the chunks, merging adjacent text for easier assertions.
fn run(chunks: &[&str]) -> Vec<Item> {
    let mut parser = ToolCallParser::default();
    let mut items: Vec<Item> = chunks.iter().flat_map(|c| parser.feed(c)).collect();
    items.extend(parser.finish());
    let mut merged: Vec<Item> = Vec::new();
    for item in items {
        match (merged.last_mut(), item) {
            (Some(Item::Text(last)), Item::Text(more)) => last.push_str(&more),
            (_, item) => merged.push(item),
        }
    }
    merged
}

const CALL: &str = "<tool_call>\n{\"name\": \"Read\", \"arguments\": {\"file_path\": \"a.py\"}}\n</tool_call>";

#[test]
fn plain_text() {
    assert_eq!(run(&["hello ", "world"]), [text("hello world")]);
}

#[test]
fn text_then_call_split_across_chunks() {
    let all = format!("Let me look.\n{CALL}");
    for size in [1, 3, 7, all.len()] {
        let chunks: Vec<String> =
            all.as_bytes().chunks(size).map(|c| String::from_utf8(c.to_vec()).unwrap()).collect();
        let chunks: Vec<&str> = chunks.iter().map(String::as_str).collect();
        assert_eq!(run(&chunks), [text("Let me look.\n"), tool("Read", json!({"file_path": "a.py"}))]);
    }
}

#[test]
fn multiple_calls() {
    let second = CALL.replace("a.py", "b.py");
    let out = run(&[&format!("{CALL}\n{second}")]);
    assert!(matches!(out[..], [Item::Tool(_), Item::Text(_), Item::Tool(_)]));
    assert_eq!(out[2], tool("Read", json!({"file_path": "b.py"})));
}

#[test]
fn partial_open_tag_is_held_back_until_decided() {
    let mut parser = ToolCallParser::default();
    assert_eq!(parser.feed("abc <tool_"), [text("abc ")]);
    assert_eq!(parser.feed("x"), [text("<tool_x")]);
    assert_eq!(parser.feed("日本<tool"), [text("日本")]);
}

#[test]
fn tag_mentioned_in_prose_stays_text() {
    assert_eq!(run(&["<tool_call>not json</tool_call>"]), [text("<tool_call>not json</tool_call>")]);
}

#[test]
fn broken_json_is_reported_as_bad_call() {
    let raw = r#"<tool_call>{"name": "Write", "arguments": {"content": "a"b"}}</tool_call>"#;
    assert_eq!(run(&[raw]), [Item::Bad { raw: raw.into(), closed: true }]);
}

#[test]
fn call_cut_off_at_end_of_output_is_bad_and_unclosed() {
    let raw = "<tool_call>\n{\"name\": \"Write\", \"arguments\": {\"content\": \"line 1\\nline";
    assert_eq!(run(&[raw]), [Item::Bad { raw: raw.into(), closed: false }]);
}

#[test]
fn unterminated_call_with_complete_json() {
    let raw = r#"<tool_call>{"name": "Bash", "arguments": {"command": "ls"}}"#;
    assert_eq!(run(&[raw]), [tool("Bash", json!({"command": "ls"}))]);
}

#[test]
fn a_closing_tag_inside_the_arguments_does_not_end_the_call() {
    let inner = r#"{"name": "Write", "arguments": {"file_path": "a.rs", "content": "const CLOSE: &str = \"</tool_call>\"; // and </tool_call> again"}}"#;
    let all = format!("Writing.\n<tool_call>\n{inner}\n</tool_call>\nguess");
    let written = tool("Write", json!({"file_path": "a.rs", "content": "const CLOSE: &str = \"</tool_call>\"; // and </tool_call> again"}));
    for size in [1, 5, 40, all.len()] {
        let chunks: Vec<String> = all.as_bytes().chunks(size).map(|c| String::from_utf8(c.to_vec()).unwrap()).collect();
        let chunks: Vec<&str> = chunks.iter().map(String::as_str).collect();
        assert_eq!(run(&chunks), [text("Writing.\n"), written.clone(), text("\nguess")], "chunks of {size}");
    }
    // Cut off after the tag in the string: whole JSON is a call, anything else is cut off...
    assert_eq!(run(&[&format!("<tool_call>{inner}")]), [written]);
    let cut = r#"<tool_call>{"name": "Write", "arguments": {"content": "</tool_call> and then"#;
    assert_eq!(run(&[cut]), [Item::Bad { raw: format!("<tool_call>{}</tool_call>", r#"{"name": "Write", "arguments": {"content": ""#), closed: true }, text(" and then")]);
    // ...and JSON that breaks off before the tag is a bad call that ends there, the next call its own.
    let broken = r#"<tool_call>{"name": "Write", "arguments": {"content": "x"}</tool_call>"#;
    let out = run(&[&format!("{broken}\n{CALL}")]);
    assert_eq!(out, [Item::Bad { raw: broken.into(), closed: true }, text("\n"), tool("Read", json!({"file_path": "a.py"}))]);
    // The same when the output ends in the next call, before its closing tag.
    let unclosed = CALL.strip_suffix("</tool_call>").unwrap();
    let out = run(&[&format!("{broken}\n{unclosed}")]);
    assert_eq!(out, [Item::Bad { raw: broken.into(), closed: true }, text("\n"), tool("Read", json!({"file_path": "a.py"}))]);
}

#[test]
fn a_long_call_in_small_chunks_is_found_where_it_ends() {
    // Wide characters, one per chunk: what was searched for the closing tag is not searched
    // again, and the place to go on from must not fall into a character.
    let content = "日本語のファイル</tool".repeat(30);
    let all = format!("<tool_call>{{\"name\": \"Write\", \"arguments\": {{\"content\": \"{content}\"}}}}</tool_call>after");
    let chunks: Vec<String> = all.chars().map(String::from).collect();
    let chunks: Vec<&str> = chunks.iter().map(String::as_str).collect();
    assert_eq!(run(&chunks), [tool("Write", json!({"content": content})), text("after")]);
}

#[test]
fn parse_call_variants() {
    let call = |name: &str, input: Value| Some(Call { name: name.into(), input, bare: false });
    assert_eq!(parse_call("```json\n{\"name\": \"X\", \"input\": {\"a\": 1}}\n```"), call("X", json!({"a": 1})));
    assert_eq!(parse_call(r#"{"name": "X", "arguments": "{\"a\": 1}"}"#), call("X", json!({"a": 1})));
    assert_eq!(parse_call(r#"{"name": "X"}"#), call("X", json!({})));
    assert_eq!(parse_call(r#"{"arguments": {}}"#), None);
    assert_eq!(parse_call(r#"{"name": "X", "arguments": null}"#), None);
    assert_eq!(parse_call(r#"{"name": "X", "arguments": [1]}"#), None);
}

#[test]
fn arguments_written_next_to_the_name_are_taken() {
    let bare = |name: &str, input: Value| Some(Call { name: name.into(), input, bare: true });
    assert_eq!(parse_call(r#"{"name": "shell", "command": "ls", "timeout": 5}"#), bare("shell", json!({"command": "ls", "timeout": 5})));
    assert_eq!(parse_call(r#"{"name": "skill", "id": "opencode"}"#), bare("skill", json!({"id": "opencode"})));
    assert_eq!(parse_call(r#"{"type": "tool_use", "id": "toolu_1", "name": "Bash", "command": "ls"}"#), bare("Bash", json!({"command": "ls"})));
    // With "arguments" there, what is next to the name does not count.
    let both = parse_call(r#"{"name": "shell", "command": "a", "arguments": {"command": "b"}}"#).unwrap();
    assert_eq!((both.input, both.bare), (json!({"command": "b"}), false));
    // A call without any arguments stays one.
    assert!(!parse_call(r#"{"type": "tool_use", "id": "toolu_1", "name": "X"}"#).unwrap().bare);
}

#[test]
fn stop_scanner_across_chunks() {
    let mut scanner = StopScanner::new(&["\n\nHuman:".into(), "STOP".into()]);
    let out = scanner.feed("Hello\n\nHu") + &scanner.feed("man: more");
    assert_eq!(out, "Hello");
    assert_eq!(scanner.hit.as_deref(), Some("\n\nHuman:"));
    assert_eq!(scanner.feed("ignored"), "");
}

#[test]
fn stop_scanner_holds_back_only_possible_prefixes() {
    let mut scanner = StopScanner::new(&["STOP".into()]);
    assert_eq!(scanner.feed("abc ST"), "abc ");
    assert_eq!(scanner.feed("ART"), "START");
    assert_eq!(scanner.flush(), "");
    assert_eq!(StopScanner::new(&[]).feed("x"), "x");
    let mut scanner = StopScanner::new(&["終わり".into()]);
    assert_eq!(scanner.feed("では終"), "では");
    assert_eq!(scanner.feed("了"), "終了");
}
