//! Text of what `read` fetches: Confluence/Jira HTML, Office files, PDF, text files. A file that
//! has none to give (a picture, a scanned PDF, any other format), or whose text is not what was
//! asked for, is handed over as it is (originals.rs).
//!
//! The libraries were picked on real Japanese company files (2026-11-05): dom_query for HTML
//! (compact tables), office_oxide for Office (shape and text box text in Excel, no furigana),
//! unpdf for PDF (few broken lines). What they leave is tidied here: spreadsheets come with
//! thousands of empty cells, and some PDFs write kanji as Kangxi radicals (⾏ for 行), which look
//! the same but match no search. Zip files (archive.rs) and draw.io diagrams (drawio.rs) have
//! their own readers.

mod archive;
mod drawio;

use std::io::Cursor;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::LazyLock;
use std::time::Duration;

use office_oxide::DocumentFormat;
use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use super::originals::{Handover, Why, HANDOVER};
pub(super) use archive::{split as split_archive, Archive, ARCHIVE};

/// Bigger files are not downloaded.
pub(super) const MAX_DOWNLOAD: usize = 50 * 1024 * 1024;

pub(super) fn too_big() -> String {
    format!("the file is too big to read (over {} MB)", MAX_DOWNLOAD / 1_048_576)
}

/// A download's bytes, within MAX_DOWNLOAD, and its content type (without its parameters).
pub(super) async fn body_within(service: super::Service, response: reqwest::Response) -> Result<(Vec<u8>, Option<String>), String> {
    body_of(service.label(), response).await
}

/// The same, of the system called `label`.
pub(super) async fn body_of(label: &str, response: reqwest::Response) -> Result<(Vec<u8>, Option<String>), String> {
    use futures_util::StreamExt;
    if response.content_length().is_some_and(|n| n as usize > MAX_DOWNLOAD) {
        return Err(too_big());
    }
    let mime = response.headers().get("content-type").and_then(|v| v.to_str().ok());
    let mime = mime.map(|m| m.split(';').next().unwrap_or(m).trim().to_string());
    let mut bytes = Vec::new();
    let mut body = response.bytes_stream();
    while let Some(chunk) = body.next().await {
        // Without the address: Backlog's carries the API key.
        let chunk = chunk.map_err(|e| format!("the download from {label} broke off ({})", crate::tachyon::error_chain(&e.without_url())))?;
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MAX_DOWNLOAD {
            return Err(too_big());
        }
    }
    Ok((bytes, mime))
}
/// A conversion that takes longer is given up.
const CONVERT_TIMEOUT: Duration = Duration::from_secs(90);

/// Extensions of files read as text.
const TEXT_EXTENSIONS: &[&str] = &[
    "txt", "md", "markdown", "rst", "csv", "tsv", "json", "jsonc", "xml", "yaml", "yml", "toml", "ini", "cfg", "conf",
    "properties", "log", "sql", "sh", "bash", "bat", "cmd", "ps1", "py", "java", "kt", "kts", "scala", "groovy", "gradle",
    "js", "jsx", "mjs", "cjs", "ts", "tsx", "vue", "svelte", "css", "scss", "less", "c", "h", "cc", "cpp", "hpp", "cs",
    "go", "rs", "swift", "m", "mm", "rb", "php", "pl", "lua", "r", "dart", "tf", "proto", "graphql", "dockerfile",
    "makefile", "gitignore", "env", "svg", "jsp", "aspx", "vb", "vbs", "pas", "cob", "cbl", "asm", "s",
];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Pdf,
    Office(DocumentFormat),
    Zip,
    Drawio,
    Html,
    Text,
}

fn kind_of(name: &str, mime: Option<&str>, bytes: &[u8]) -> Option<Kind> {
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit_once('.').map_or(lower.as_str(), |(_, ext)| ext);
    let mime = mime.unwrap_or_default().to_ascii_lowercase();
    if ext == "pdf" || mime == "application/pdf" || bytes.starts_with(b"%PDF-") {
        return Some(Kind::Pdf);
    }
    if let Some(format) = DocumentFormat::from_extension(ext) {
        return Some(Kind::Office(format));
    }
    if archive::is_zip(ext, &mime, bytes) {
        return Some(Kind::Zip);
    }
    if drawio::is_drawio(ext, &mime, bytes) {
        return Some(Kind::Drawio);
    }
    if ["html", "htm", "xhtml"].contains(&ext) || mime == "text/html" {
        return Some(Kind::Html);
    }
    let textual_mime = mime.starts_with("text/")
        || ["application/json", "application/xml", "application/javascript", "application/x-yaml", "application/x-sh"]
            .contains(&mime.as_str());
    // No NUL bytes near the start: text (source files with extensions nobody listed).
    let looks_textual = !bytes.iter().take(8192).any(|b| *b == 0);
    (TEXT_EXTENSIONS.contains(&ext) || textual_mime || looks_textual).then_some(Kind::Text)
}

/// Whether the file is read as plain text (source code, logs, CSV…), not converted.
pub(super) fn is_plain_text(name: &str, mime: Option<&str>, bytes: &[u8]) -> bool {
    kind_of(name, mime, bytes) == Some(Kind::Text)
}

/// "   1<tab>first line": line numbers for source code, like Claude Code's own Read tool.
pub(super) fn numbered(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let width = lines.len().to_string().len();
    let mut out = String::with_capacity(text.len() + lines.len() * (width + 1));
    for (i, line) in lines.iter().enumerate() {
        out.push_str(&format!("{:>width$}\t{line}\n", i + 1));
    }
    out
}

/// The file's text (Markdown where the format has structure). Blocking: see `convert`.
#[cfg(test)]
pub(super) fn to_text(name: &str, mime: Option<&str>, bytes: Vec<u8>) -> Result<String, String> {
    to_text_in(name, mime, bytes.into(), &Job::default())
}

/// What a conversion is part of: the read it is done for.
#[derive(Clone, Copy, Default)]
struct Job<'a> {
    /// A zip's list and files take their ids from it (the id being read).
    archive: Option<&'a Archive>,
    /// Where a file goes that is handed over as it is (None: nowhere, it is an error then).
    handover: Option<&'a Handover>,
}

/// `to_text` as a part of `job`. In place of the text of a file that has none, or whose text is
/// not what the read asks for: where the file itself was saved.
fn to_text_in(name: &str, mime: Option<&str>, bytes: bytes::Bytes, job: &Job) -> Result<String, String> {
    let kind = kind_of(name, mime, &bytes);
    let deeper = job.archive.is_some_and(|a| a.entry.is_some());
    if kind != Some(Kind::Zip) && deeper {
        return Err(format!("{name} is not a zip file: read it without the !/… part"));
    }
    // The same id is the same place: a file in a zip has the zip's id and its path there.
    let id = job.archive.map(|a| a.id.as_str()).filter(|id| !id.is_empty()).unwrap_or(name);
    let hand_over = |why: Why, error: String| match job.handover {
        Some(handover) => handover.save(id, name, &bytes, why),
        None => Err(error),
    };
    // The file itself is asked for: a zip that is gone into is not it yet.
    if !deeper && let Some(handover) = job.handover.filter(|handover| handover.wanted) {
        return handover.save(id, name, &bytes, Why::Asked);
    }
    let Some(kind) = kind else {
        return hand_over(Why::NotText, format!("{name} is not a kind of file that can be read as text"));
    };
    let text = match kind {
        Kind::Zip => return archive::read(name, &bytes, job),
        Kind::Drawio => drawio::to_text(&bytes),
        Kind::Pdf => unpdf::parse_bytes(&bytes).map_err(|e| format!("cannot read the PDF ({e})")).and_then(|doc| {
            unpdf::render::to_markdown(&doc, &unpdf::render::RenderOptions::default()).map_err(|e| format!("cannot convert the PDF ({e})"))
        }),
        Kind::Office(format) => office_oxide::Document::from_reader(Cursor::new(bytes.clone()), format)
            .map_err(|e| format!("cannot read {name} ({e})"))
            .map(|doc| {
                let markdown = doc.to_markdown();
                if matches!(format, DocumentFormat::Xlsx | DocumentFormat::Xls) { compact_tables(&markdown) } else { markdown }
            }),
        Kind::Html => Ok(html_to_markdown(&decode_text(&bytes))),
        Kind::Text => Ok(decode_text(&bytes)),
    };
    let text = match text {
        Ok(text) => normalize_cjk(&text),
        // Broken, or locked with a password: the user may still open it.
        Err(error) => return hand_over(Why::Failed(error.clone()), error),
    };
    if text.trim().is_empty() {
        return hand_over(Why::NoText, format!("{name} has no text (a scanned PDF or a picture, maybe)"));
    }
    Ok(text)
}

/// `to_text` off the async threads, with a time limit; a library that panics on a strange file
/// gives an error.
pub(super) async fn convert(name: String, mime: Option<String>, bytes: Vec<u8>) -> Result<String, String> {
    let label = name.clone();
    let archive = ARCHIVE.try_with(Clone::clone).ok();
    let handover = HANDOVER.try_with(Clone::clone).ok().filter(|handover| handover.open());
    let work = tokio::task::spawn_blocking(move || {
        let job = Job { archive: archive.as_ref(), handover: handover.as_deref() };
        catch_unwind(AssertUnwindSafe(|| to_text_in(&name, mime.as_deref(), bytes.into(), &job)))
            .unwrap_or_else(|_| Err(format!("the converter failed on {name}")))
    });
    match tokio::time::timeout(CONVERT_TIMEOUT, work).await {
        Ok(Ok(result)) => result,
        Ok(Err(e)) => Err(format!("the converter failed on {label} ({e})")),
        Err(_) => Err(format!("converting {label} took too long")),
    }
}

/// Confluence's and Jira's rendered HTML as Markdown, as plain as it can be: for a model, not a
/// Markdown renderer.
pub(super) fn html_to_markdown(html: &str) -> String {
    // The text's own backslashes are kept out of the way while dom_query escapes: after one of
    // them it does not escape, and the two could not be told apart afterwards.
    let html = pre_lines(html).replace('\\', OWN_BACKSLASH);
    let markdown = dom_query::Document::from(html.as_str()).md(None).to_string();
    squeeze_blank_lines(&unescape_markdown(&markdown).replace(OWN_BACKSLASH, "\\"))
}

/// Stands for a backslash of the text itself while it is converted (a private use character).
const OWN_BACKSLASH: &str = "\u{E000}";

/// Line breaks in `<pre>` written as `<br/>` (Confluence's code blocks often are) as real ones:
/// dom_query takes a `<pre>`'s text as it is, and the code would end up on one line.
fn pre_lines(html: &str) -> std::borrow::Cow<'_, str> {
    static PRE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<pre\b.*?</pre>").expect("pre pattern"));
    static BR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").expect("br pattern"));
    PRE.replace_all(html, |m: &regex::Captures<'_>| BR.replace_all(&m[0], "\n").into_owned())
}

/// dom_query's backslashes before Markdown's special characters (`\.`, `\(`, `\_`…) taken out
/// again, outside code: version numbers, paths and code in prose read as they are written.
fn unescape_markdown(markdown: &str) -> String {
    const ESCAPED: &[char] = &['`', '*', '_', '{', '}', '[', ']', '<', '>', '(', ')', '#', '+', '.', '!', '|', '"'];
    let mut out = String::with_capacity(markdown.len());
    let mut fenced = false;
    for line in markdown.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if fenced || line.trim_start().starts_with("```") {
            out.push_str(line);
            continue;
        }
        let mut code = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match (c, chars.peek()) {
                // An escaped backtick stays escaped inside code and becomes a backtick outside.
                ('\\', Some(&next)) if ESCAPED.contains(&next) => {
                    if code {
                        out.push(c);
                    }
                    out.push(next);
                    chars.next();
                }
                ('`', _) => {
                    code = !code;
                    out.push(c);
                }
                _ => out.push(c),
            }
        }
    }
    out
}

/// UTF-8 (with or without BOM), UTF-16 with BOM, else Shift_JIS (Windows-31J).
fn decode_text(bytes: &[u8]) -> String {
    if let Some((encoding, bom)) = encoding_rs::Encoding::for_bom(bytes) {
        return encoding.decode_without_bom_handling(&bytes[bom..]).0.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => encoding_rs::SHIFT_JIS.decode(bytes).0.into_owned(),
    }
}

/// Markdown table rows without their empty cells, and no rows that end up empty: a spreadsheet's
/// layout grid (方眼紙) otherwise turns into hundreds of thousands of `|  |`.
pub(super) fn compact_tables(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len() / 4);
    for line in markdown.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('|') {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let cells: Vec<&str> = trimmed.trim_matches('|').split('|').map(str::trim).filter(|c| !c.is_empty()).collect();
        let separator = cells.iter().all(|c| c.chars().all(|ch| matches!(ch, '-' | ':')));
        if cells.is_empty() || separator {
            continue;
        }
        out.push_str("| ");
        out.push_str(&cells.join(" | "));
        out.push_str(" |\n");
    }
    squeeze_blank_lines(&out)
}

/// Kangxi radicals, CJK radical supplements and compatibility ideographs as the ordinary kanji
/// they stand for (PDF fonts often map to those). Everything else is left as it is: a full NFKC
/// would also turn ① into 1 and full-width letters into ASCII.
pub(super) fn normalize_cjk(text: &str) -> String {
    let odd = |c: char| matches!(c as u32, 0x2E80..=0x2FDF | 0xF900..=0xFAFF | 0x2F800..=0x2FA1F);
    if !text.chars().any(odd) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if odd(c) {
            out.extend(std::iter::once(c).nfkc());
        } else {
            out.push(c);
        }
    }
    out
}

/// At most one blank line in a row, no blank lines at the ends.
fn squeeze_blank_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for line in text.lines() {
        if line.trim().is_empty() {
            blank += 1;
            continue;
        }
        if blank > 0 && !out.is_empty() {
            out.push('\n');
        }
        blank = 0;
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreadsheet_tables_lose_their_empty_cells() {
        let markdown = "## Sheet1\n\n| 画面 |  |  | 遷移先 |\n| --- | --- | --- | --- |\n|  |  |  |  |\n|  | 戻る |  |  |\n\n\n\nend\n";
        assert_eq!(compact_tables(markdown), "## Sheet1\n\n| 画面 | 遷移先 |\n| 戻る |\n\nend\n");
    }

    #[test]
    fn radicals_become_kanji_and_the_rest_stays() {
        assert_eq!(normalize_cjk("⾏⼊⼒ ①ＡＢ ｶﾅ 行"), "行入力 ①ＡＢ ｶﾅ 行");
        assert_eq!(normalize_cjk("\u{F9DC}"), "隆");
    }

    #[test]
    fn text_files_in_shift_jis_are_decoded() {
        let (sjis, _, _) = encoding_rs::SHIFT_JIS.encode("設計書,画面");
        assert_eq!(to_text("a.csv", None, sjis.into_owned()).unwrap(), "設計書,画面");
        assert_eq!(to_text("b.txt", None, "\u{FEFF}日本語".as_bytes().to_vec()).unwrap(), "日本語");
        // Unknown extension, but text.
        assert_eq!(to_text("Jenkinsfile", None, b"pipeline {}".to_vec()).unwrap(), "pipeline {}");
        assert!(to_text("x.bin", Some("application/octet-stream"), vec![0, 1, 2]).is_err());
    }

    #[test]
    fn source_code_gets_line_numbers() {
        let code: String = (1..=10).map(|i| format!("line {i}\n")).collect();
        let text = numbered(&code);
        assert!(text.starts_with(" 1\tline 1\n"), "{text}");
        assert!(text.ends_with("10\tline 10\n"), "{text}");
        assert!(is_plain_text("a.cpp", None, b"int x;"));
        assert!(!is_plain_text("a.pdf", None, b"%PDF-1.7"));
    }

    #[test]
    fn code_blocks_keep_their_lines_and_prose_loses_the_backslashes() {
        let html = "<p>Ver 5.7.1.11 (SampleApp.ini) _flag_ a*b [x]</p><pre>if (a) {<br/>    b();<br />}</pre><p>`x\\.y` C:\\Users\\n</p>";
        let markdown = html_to_markdown(html);
        assert!(markdown.contains("Ver 5.7.1.11 (SampleApp.ini) _flag_ a*b [x]"), "{markdown}");
        assert!(markdown.contains("```\nif (a) {\n    b();\n}\n```"), "{markdown}");
        assert!(markdown.contains(r"`x\.y` C:\Users\n"), "{markdown}");
    }

    #[test]
    fn html_becomes_compact_markdown() {
        let html = "<h2>概況</h2><table><tr><th>項目</th><th>内容</th></tr><tr><td>目的</td><td>変更</td></tr></table><script>x()</script>";
        let markdown = html_to_markdown(html);
        assert!(markdown.starts_with("## 概況\n"), "{markdown}");
        assert!(markdown.contains("| 目的 | 変更 |"), "{markdown}");
        assert!(!markdown.contains("x()"));
    }

    #[tokio::test]
    async fn broken_office_files_give_an_error() {
        let result = convert("a.docx".into(), None, b"PK\x03\x04 not really".to_vec()).await;
        assert!(result.is_err());
        let result = convert("a.pdf".into(), None, b"%PDF-1.7 broken".to_vec()).await;
        assert!(result.is_err());
    }
}
