//! Files the model can read through Tachyon's read_media tool.
//!
//! Two sources: image/PDF blocks the client sends (e.g. Claude Code's Read on a .png), and local
//! files the model asks the bridge to attach with ATTACH_TOOL (e.g. .docx the client can't read).
//!
//! Tachyon deletes an uploaded file once every chat that references it is gone, and the proxy
//! deletes each request's chat afterwards. So the first chat that attaches a file is kept as its
//! "holder" until the app quits; later requests reuse the cached file id (deduped by content).

mod source;
mod store;

use std::sync::LazyLock;

use bytes::Bytes;
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub use source::{resolve_path, source_from_block};
pub use store::AttachmentStore;

/// Formats the Tachyon web UI accepts (extension -> MIME type).
pub const EXTENSIONS: [(&str, &str); 12] = [
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("pdf", "application/pdf"),
    ("pptx", "application/vnd.openxmlformats-officedocument.presentationml.presentation"),
    ("xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
    ("docx", "application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
    ("md", "text/markdown"),
    ("txt", "text/plain"),
    ("csv", "text/csv"),
];
const IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];
/// Types a client's image/document block can carry (MIME type -> extension).
const BLOCK_TYPES: [(&str, &str); 5] =
    [("image/png", "png"), ("image/jpeg", "jpg"), ("image/gif", "gif"), ("image/webp", "webp"), ("application/pdf", "pdf")];
pub const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_FILE_BYTES: usize = 50 * 1024 * 1024;
pub const MAX_ATTACHMENTS: usize = 10; // per message, like the web UI

pub const ATTACH_TOOL: &str = "tachyon_attach_file";
pub const READ_MEDIA: &str = "read_media"; // Tachyon's own tool for reading attachments
/// Written into the visible reply when the bridge attaches a file, so later turns (whose history
/// comes back from the client) know to attach it again.
pub const MARKER: &str = "📎 Attached for Tachyon: ";

static MARKER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?m){}(.+?)\s*$", regex::escape(MARKER))).expect("valid regex"));

pub fn mime_for_extension(ext: &str) -> Option<&'static str> {
    EXTENSIONS.iter().find(|(e, _)| *e == ext).map(|(_, mime)| *mime)
}

fn block_extension(mime: &str) -> Option<&'static str> {
    BLOCK_TYPES.iter().find(|(m, _)| *m == mime).map(|(_, ext)| *ext)
}

pub fn attach_tool_def() -> Value {
    let formats: Vec<&str> = EXTENSIONS.iter().map(|(ext, _)| *ext).collect();
    json!({
        "name": ATTACH_TOOL,
        "description": format!(
            "Attach a file from the user's computer to this chat so you can read it with your \
             built-in read_media tool. Use it for files your other tools cannot read, such as \
             Office documents (.docx, .pptx, .xlsx), PDFs and images. Supported formats: {}. This \
             tool is run by the bridge itself; once a file is attached it stays available for the \
             rest of the conversation.",
            formats.join(", ")
        ),
        "input_schema": {
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Absolute path of the file (a relative path is resolved against the working directory).",
                }
            },
            "required": ["path"],
        },
    })
}

/// A file to attach, as a request names it. `source::load` gets its content.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// Bytes the client sent.
    Inline { name: String, mime: String, data: Bytes },
    /// A file on the user's computer: absolute, with `~` or variables, or relative to the
    /// client's working directory.
    Path(String),
    /// A file to download.
    Url { name: String, url: String },
}

impl Source {
    pub fn path(path: &str) -> Self {
        Source::Path(path.into())
    }
}

/// The content of a file to attach, of a format and a size Tachyon accepts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Loaded {
    pub name: String,
    pub mime: String,
    pub data: Bytes,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attachment {
    pub file_id: String,
    pub name: String,
    pub mime: String,
}

impl Attachment {
    pub fn item_type(&self) -> &'static str {
        if IMAGE_TYPES.contains(&self.mime.as_str()) { "image" } else { "file" }
    }

    pub fn notice(&self) -> String {
        format!(
            "[Attached file \"{}\" (file_id: {}). Read it by calling the built-in read_media tool \
             natively with this file_id (a real function call, not a <tool_call> text block).]",
            self.name, self.file_id
        )
    }
}

pub(crate) fn sha256_hex(parts: &[&[u8]]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn find_markers(text: &str) -> Vec<String> {
    MARKER_RE.captures_iter(text).map(|c| c[1].trim().to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_roundtrip() {
        let text = format!("Done.\n\n{MARKER}C:\\docs\\a b.docx\n\nnext\n{MARKER}/tmp/x.pdf");
        assert_eq!(find_markers(&text), ["C:\\docs\\a b.docx", "/tmp/x.pdf"]);
    }
}
