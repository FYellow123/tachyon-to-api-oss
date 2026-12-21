//! The request as tagged text: system prompt, tool definitions (Anthropic-defined tools spelled
//! out) and the conversation, with placeholders for images and files to attach.

use std::borrow::Cow;
use std::collections::HashMap;

use serde::Serialize;
use serde_json::{json, Value};

use super::texts::IMAGE_OMITTED;
use super::{compact, dumps};
use crate::attachments::{find_markers, source_from_block, Source};
use crate::json::str_of;

pub(super) fn render_system(system: &Value) -> String {
    match system {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .map(|b| str_of(&b["text"]))
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => String::new(),
    }
}

pub(super) fn render_tools(tools: &[Cow<'_, Value>]) -> String {
    let no_schema = json!({});
    tools
        .iter()
        .map(|tool| {
            format!(
                "<tool name=\"{}\">\n<description>\n{}\n</description>\n<input_schema>{}</input_schema>\n</tool>",
                str_of(&tool["name"]),
                str_of(&tool["description"]).trim(),
                compact(tool.get("input_schema").unwrap_or(&no_schema))
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Anthropic-defined client tools are declared without input_schema ({"type": "bash_20250124",
/// "name": "bash"}); the model is trained on their inputs, but here they have to be spelled out.
pub(super) fn anthropic_tool(tool: &Value) -> Option<Value> {
    let kind = str_of(&tool["type"]);
    let name = tool["name"].as_str().filter(|n| !n.is_empty())?;
    let file_commands = json!({
        "path": {"type": "string"},
        "file_text": {"type": "string", "description": "create: the whole file content"},
        "old_str": {"type": "string", "description": "str_replace: text that occurs exactly once"},
        "new_str": {"type": "string", "description": "str_replace: replacement text"},
        "insert_line": {"type": "integer", "description": "insert: insert after this line (0 = top)"},
        "insert_text": {"type": "string", "description": "insert: text to insert"},
        "view_range": {"type": "array", "items": {"type": "integer"},
                       "description": "view: optional [first_line, last_line] (-1 = end of file)"},
    });
    let with_command = |commands: &[&str], extra: Value| {
        let mut properties = json!({"command": {"type": "string", "enum": commands}});
        let map = properties.as_object_mut().expect("object");
        map.extend(file_commands.as_object().expect("object").clone());
        map.extend(extra.as_object().expect("object").clone());
        properties
    };
    let (description, properties, required): (&str, Value, Vec<&str>) = if kind.starts_with("bash_") {
        (
            "Run a command in a persistent bash shell and get its output; send {\"restart\": true} \
             to restart the shell.",
            json!({"command": {"type": "string"}, "restart": {"type": "boolean"}}),
            vec![],
        )
    } else if kind.starts_with("text_editor_") {
        (
            "View, create and edit files. Commands: view (path, optional view_range; a directory \
             path lists it), create (path, file_text), str_replace (path, old_str, new_str), insert \
             (path, insert_line, insert_text).",
            with_command(&["view", "create", "str_replace", "insert"], json!({})),
            vec!["command", "path"],
        )
    } else if kind.starts_with("memory_") {
        (
            "Your memory directory (/memories), kept across conversations: check it before starting \
             a task and record progress and learnings in it. Commands: view (path, optional \
             view_range), create (path, file_text), str_replace (path, old_str, new_str), insert \
             (path, insert_line, insert_text), delete (path), rename (old_path, new_path).",
            with_command(
                &["view", "create", "str_replace", "insert", "delete", "rename"],
                json!({"old_path": {"type": "string"}, "new_path": {"type": "string"}}),
            ),
            vec!["command"],
        )
    } else {
        return None;
    };
    Some(json!({
        "name": name,
        "description": description,
        "input_schema": {"type": "object", "properties": properties, "required": required},
    }))
}

#[derive(Default)]
pub(super) struct Renderer {
    tool_names: HashMap<String, String>,
    pub(super) sources: Vec<Source>,
}

impl Renderer {
    fn attach(&mut self, source: Source) -> String {
        self.sources.push(source);
        format!("[[tachyon-attachment:{}]]", self.sources.len() - 1)
    }

    fn block(&mut self, block: &Value, fallback: &str) -> String {
        if let Some(source) = source_from_block(block) {
            return self.attach(source);
        }
        if block["source"]["type"] == "file" {
            return format!("[{} omitted: Files API file_id references cannot be forwarded]", str_of(&block["type"]));
        }
        fallback.into()
    }

    /// Messages a chat already holds are not rendered again; the results of their tool calls may
    /// follow, and are labelled with the tools' names.
    pub(super) fn skip(&mut self, messages: &[Value]) {
        for block in messages.iter().filter_map(|m| m["content"].as_array()).flatten() {
            if block["type"] == "tool_use" {
                self.tool_names.insert(str_of(&block["id"]).into(), str_of(&block["name"]).into());
            }
        }
    }

    pub(super) fn messages(&mut self, messages: &[Value]) -> String {
        messages
            .iter()
            .map(|message| {
                let role = if message["role"] == "assistant" { "assistant" } else { "user" };
                let body = self.content(&message["content"], role);
                format!("<{role}>\n{body}\n</{role}>")
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// A text block: as it is, then a placeholder for each file the bridge attached in an
    /// earlier turn (its markers in the assistant's text).
    fn text(&mut self, text: &str, role: &str, parts: &mut Vec<String>) {
        parts.push(text.into());
        if role == "assistant" {
            for path in find_markers(text) {
                let placeholder = self.attach(Source::path(&path));
                parts.push(placeholder);
            }
        }
    }

    fn content(&mut self, content: &Value, role: &str) -> String {
        // The history is read where it is: its images and tool results are large.
        let blocks: &[Value] = match content {
            Value::Array(blocks) => blocks,
            _ => &[],
        };
        let mut parts: Vec<String> = Vec::new();
        if let Value::String(text) = content {
            self.text(text, role, &mut parts);
        }
        for block in blocks {
            let kind = str_of(&block["type"]);
            match kind {
                "text" => self.text(str_of(&block["text"]), role, &mut parts),
                "tool_use" => {
                    self.tool_names.insert(str_of(&block["id"]).into(), str_of(&block["name"]).into());
                    /// A tool call as the model is asked to write it.
                    #[derive(Serialize)]
                    struct Call<'a> {
                        name: &'a Value,
                        arguments: &'a Value,
                    }
                    let no_input = json!({});
                    let arguments = match &block["input"] {
                        Value::Null => &no_input,
                        input => input,
                    };
                    parts.push(format!("<tool_call>\n{}\n</tool_call>", dumps(&Call { name: &block["name"], arguments })));
                }
                "tool_result" => {
                    let rendered = self.tool_result(block);
                    parts.push(rendered);
                }
                "thinking" | "redacted_thinking" => {}
                "image" => {
                    let rendered = self.block(block, IMAGE_OMITTED);
                    parts.push(rendered);
                }
                "document" => {
                    let source = &block["source"];
                    if source["type"] == "text" {
                        parts.push(format!("<document>\n{}\n</document>", str_of(&source["data"])));
                    } else if source["type"] == "content" {
                        // custom content: a list of blocks
                        let inner = self.content(&source["content"], role);
                        parts.push(format!("<document>\n{inner}\n</document>"));
                    } else {
                        let rendered = self.block(block, "[document omitted: only PDF documents can be forwarded]");
                        parts.push(rendered);
                    }
                }
                "server_tool_use" => parts.push(format!("[used server tool {}]", str_of(&block["name"]))),
                kind if kind.ends_with("_tool_result") => parts.push(dumps(&block["content"])),
                kind => parts.push(format!("[{kind} block omitted]")),
            }
        }
        parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n")
    }

    fn tool_result(&mut self, block: &Value) -> String {
        let tool_id = str_of(&block["tool_use_id"]);
        let content = match &block["content"] {
            Value::String(text) => text.clone(),
            Value::Array(items) => items
                .iter()
                .map(|b| match str_of(&b["type"]) {
                    "text" => str_of(&b["text"]).to_string(),
                    "image" => self.block(b, IMAGE_OMITTED),
                    other => {
                        let fallback = format!("[{other} omitted]");
                        self.block(b, &fallback)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        let status = if block["is_error"].as_bool().unwrap_or(false) { " status=\"error\"" } else { "" };
        let name = self.tool_names.get(tool_id).map(String::as_str).unwrap_or_default();
        format!("<tool_result id=\"{tool_id}\" name=\"{name}\"{status}>\n{content}\n</tool_result>")
    }
}

#[cfg(test)]
mod tests {
    use crate::attachments::MARKER;
    use crate::prompt::build_prompt;
    use base64::Engine;
    use serde_json::json;

    #[test]
    fn files_api_reference_gets_a_clear_placeholder() {
        let body = json!({"messages": [{"role": "user", "content": [
            {"type": "image", "source": {"type": "file", "file_id": "file_1"}},
            {"type": "document", "source": {"type": "content", "content": [{"type": "text", "text": "custom doc"}]}},
        ]}]});
        let text = build_prompt(&body).rendered.text;
        assert!(text.contains("Files API file_id references cannot be forwarded"));
        assert!(text.contains("<document>\ncustom doc\n</document>"));
    }

    #[test]
    fn images_and_markers_become_placeholders() {
        let image = |data: &[u8]| {
            let data = base64::engine::general_purpose::STANDARD.encode(data);
            json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}})
        };
        let body = json!({
            "system": "env\n - Primary working directory: C:\\proj\n",
            "tools": [{"name": "Read", "description": "", "input_schema": {"type": "object"}}],
            "messages": [
                {"role": "user", "content": [image(b"png"), {"type": "text", "text": "what is this?"}]},
                {"role": "assistant", "content": [{"type": "text", "text": format!("ok\n{MARKER}C:\\proj\\spec.docx")}]},
                {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t", "content": [image(b"other")]}]},
            ],
        });
        let prompt = build_prompt(&body);
        assert_eq!(prompt.facts.cwd.as_deref(), Some("C:\\proj"));
        let kinds: Vec<&str> = prompt
            .rendered
            .sources
            .iter()
            .map(|source| match source {
                crate::attachments::Source::Inline { mime, .. } => mime.as_str(),
                crate::attachments::Source::Path(path) => path.as_str(),
                crate::attachments::Source::Url { url, .. } => url.as_str(),
            })
            .collect();
        assert_eq!(kinds, ["image/png", "C:\\proj\\spec.docx", "image/png"]);
        assert!(prompt.rendered.text.contains("[[tachyon-attachment:2]]"));
        assert!(prompt.rendered.text.contains("tachyon_attach_file") && prompt.rendered.text.contains("read_media"));
    }
}
