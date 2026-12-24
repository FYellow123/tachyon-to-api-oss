//! /mcp: an MCP server (Streamable HTTP, JSON answers only) with two tools that search and read
//! the company's Confluence, Jira, Bitbucket, Backlog, SharePoint, file server and Teams messages (knowledge.rs). Claude Code
//! and OpenCode call it as a client tool, so the results stay in their conversation
//! (routing/mcp.rs registers it).
//!
//! An answer is text. A file that is handed over as it is (knowledge/originals.rs) is a path in
//! that text; a picture among them is in the answer as well, as an image, for the clients known
//! to show it to the model.
//!
//! Only JSON-RPC requests are answered: no server-initiated messages, no sessions. A browser page
//! could post here (127.0.0.1), so requests from a web page's origin are refused (routes.rs, for
//! every route).

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine;
use serde_json::{json, Value};

use super::{request_id, Proxy};
use crate::knowledge::{self, Asked, Saved, SearchArgs, Source, Talk};
use crate::requests::{client_of, Failure, Record, State as RequestState, SystemCall, Track};

/// The name clients know the server by: its tools are mcp__tachyon-to-api__search and …__read.
pub const SERVER_NAME: &str = "tachyon-to-api";
/// The protocol revisions understood; the newest is offered when the client asks for another.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const TOOL_TIMEOUT: Duration = Duration::from_secs(150);
/// A bigger picture is not put into the answer (its path is there). Claude Code 2.1.333 took
/// one of 6.5 MB and made it smaller for the model, but it gives up on an answer over 16 MiB,
/// and what OpenCode does with a big one was not tried.
const MAX_INLINE_PICTURE: u64 = 3 * 1024 * 1024;
/// The clients known to show a tool result's image to the model. Another one may take it as
/// text, base64 and all (Kiro's CLI was reported to), so it gets the path alone.
const SHOW_PICTURES: [&str; 3] = ["claude_code", "codex", "opencode"];

const INSTRUCTIONS: &str = "Searches the company's internal Confluence (wiki), Jira (issues), Bitbucket \
(source code), Backlog (issues, wiki, documents, shared files), SharePoint (files and pages of the sites, Teams \
channels and OneDrive, found by what is written in them), file server (shared folders: documents of every kind, \
found by folder and file name) and Teams messages (chats, channels, meetings) with the user's own permissions. Use it whenever a question may concern internal projects, \
systems, specifications, procedures, customers or code. Above all, whenever something does not make sense from \
general knowledge (an unfamiliar name, abbreviation, code name, product, system, customer or term, or a request \
whose background you cannot work out), it is probably internal: search for it before guessing what it means, \
asking the user or saying that you do not know. Search first, then read the results that matter.";

fn tools() -> Value {
    json!([
        {
            "name": "search",
            "title": "Search Confluence, Jira, Bitbucket, Backlog, SharePoint, the file server and Teams",
            "description": "Search the company's systems with the user's permissions, all at once unless `sources` \
says otherwise: Confluence (wiki pages, blog posts, comments, and the text inside attached Office and PDF files), \
Jira (issues: summary, description, comments), Bitbucket (source code on the default branches only; other branches, \
commits and pull requests are read with `read`), Backlog (issues, wiki pages, documents, and shared files by name), \
SharePoint (the files of the sites, Teams channels and OneDrive, by name and by the text inside Office and PDF \
files; pages and list items), the file server (smb: folders and files by name only, so every word of the query \
must be in the path: use few and short words there, such as a project, customer or document name) and Teams (teams: what was \
said in chats, channels and meetings, as far as the user's Teams app keeps it: for decisions, reasons and who knows \
what that no document has; every word of the query should be in the message, so use few; personal messages are left \
out). \
Use it whenever a name, abbreviation or term is not known from general knowledge. \
Each result has an id: `read` gives its full text. Search with the words the documents themselves would \
use; when nothing fits, try synonyms, fewer or shorter keywords, or one system with CQL / JQL.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Keywords, and filters if wanted. Bitbucket: project:KEY, repo:KEY/repo (with the project key), lang:java, ext:xml. Backlog (best with sources: [\"backlog\"]): project:KEY, status:open (not done yet) or a status name, assignee:me or a person's name; filters alone list issues, e.g. \"assignee:me status:open\". SharePoint: filetype:xlsx, author:\"a name\", filename:word, path:\"https://…/sites/name\" (one site or folder). Teams (best with sources: [\"teams\"]): from:name, in:\"chat or channel name\", after:2026-12-01, before:2026-12-24; filters alone list the newest messages."},
                    "sources": {
                        "type": "array",
                        "items": {"type": "string", "enum": ["confluence", "jira", "bitbucket", "backlog", "sharepoint", "smb", "teams"]},
                        "description": "Search only these systems (default: all of them; with only cql or jql given: that system)."
                    },
                    "cql": {"type": "string", "description": "Confluence CQL used instead of the query, e.g. space = DEV and text ~ \"payment\" order by lastmodified desc."},
                    "jql": {"type": "string", "description": "Jira JQL used instead of the query, e.g. project = ABC and text ~ \"timeout\" order by updated desc."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 25, "description": "Results per system (default 10)."}
                }
            },
            "annotations": {"readOnlyHint": true, "openWorldHint": true}
        },
        {
            "name": "read",
            "title": "Read a Confluence page, Jira or Backlog issue, Bitbucket file, commit or pull request, SharePoint or file server folder or file, …",
            "description": "Read one search result, or a link, in full. Confluence: a page (with its labels, child \
pages, comments and list of attachments), blog post, comment or attachment. Jira: an issue with all its fields \
(custom ones too), comments, attachments, change history and the Bitbucket commits, branches and pull requests \
linked to it; an attachment. Bitbucket: a file (a folder lists its files) on any branch, tag or commit; a \
repository's branches, tags, commits (newest first) and pull requests; a commit or pull request with its changed \
files and diff; what one branch has that another has not; the list of repositories. Backlog: an \
issue (with its comments), wiki page, document, shared file or attachment. SharePoint and OneDrive: a file, page or \
list item (a folder or library lists what is in it, a site its libraries). File server: a file (a folder lists \
what is in it now, so the shared folders can be browsed from `smb:` down). Teams: a message with its thread (channels) \
or the messages around it; a chat's newest messages. Word, Excel, PowerPoint (also \
.doc/.xls/.ppt), PDF and text files are converted to text; source files come with line numbers; a draw.io diagram \
gives its shapes' text and connections; a zip file lists what is in it. Long texts come in parts: call again with \
the offset given at the end. A file with no text to give (a picture, a scanned PDF, any other format) is handed \
over as it is: saved on this computer, and its path given for your own tools to open; with original: true any file is.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {"type": "string", "description": "An id from search: confluence:123456, jira:ABC-123, jira-attachment:10001, bitbucket:PROJECT/repo/path/to/file (default branch), bitbucket:PROJECT/repo/path?at=develop (a branch, tag or commit), bitbucket-branches:PROJECT/repo, bitbucket-tags:PROJECT/repo, bitbucket-commits:PROJECT/repo[/path][?at=BRANCH], bitbucket-commit:PROJECT/repo/COMMIT, bitbucket-prs:PROJECT/repo[?state=open|merged|declined|all][&q=words in the title or description], bitbucket-pr:PROJECT/repo/12, bitbucket-compare:PROJECT/repo?from=BRANCH&to=BRANCH, bitbucket-repos:[PROJECT], backlog:KEY-123, backlog-wiki:123, backlog-doc:…, backlog-file:…, sharepoint:/sites/name/library/folder/file, smb:share/folder/file, teams:CHAT/MESSAGE, teams:CHAT; a file in a zip: <the zip's id>!/folder/file. Or a link: to a Confluence page (also /x/… and /display/… links), a Jira or Backlog issue, a Backlog wiki page or document, any Bitbucket page (from a project down to a commit, pull request or comparison), anything on SharePoint or OneDrive (a sharing link too), a Teams message, or a path on the file server (\\\\server\\share\\folder\\file)."},
                    "offset": {"type": "integer", "minimum": 0, "description": "Characters to skip (to read on)."},
                    "original": {"type": "boolean", "description": "true: the file itself instead of its text, saved on this computer and its path given. For when the text is not enough: to look at a PDF's or a slide's pages, compute on a workbook, unpack an archive or hand the file to another program."}
                },
                "required": ["id"]
            },
            "annotations": {"readOnlyHint": true, "openWorldHint": true}
        }
    ])
}

pub(super) async fn post(State(proxy): State<Arc<Proxy>>, headers: HeaderMap, body: Bytes) -> Response {
    let Ok(message) = serde_json::from_slice::<Value>(&body) else {
        return Json(error(Value::Null, -32700, "parse error")).into_response();
    };
    // Who calls: the window's diagram runs the dots from that client; the request log keeps it.
    let user_agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let answers: Vec<Value> = match message {
        Value::Array(batch) => {
            let mut answers = Vec::new();
            for m in batch {
                answers.extend(handle(&proxy, user_agent, m).await);
            }
            answers
        }
        single => handle(&proxy, user_agent, single).await.into_iter().collect(),
    };
    match answers.len() {
        0 => StatusCode::ACCEPTED.into_response(), // notifications and responses only
        1 if !body.trim_ascii_start().starts_with(b"[") => Json(answers.into_iter().next().unwrap_or_default()).into_response(),
        _ => Json(Value::Array(answers)).into_response(),
    }
}

/// No stream of server messages: GET is not offered.
pub(super) async fn get() -> Response {
    (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST")], "").into_response()
}

/// No Origin (a CLI client), or this computer. Checked for every route (routes.rs).
pub(super) fn local_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else { return true };
    let host = url::Url::parse(origin).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    ["127.0.0.1", "localhost", "[::1]", "::1"].contains(&host.as_str())
}

/// The answer to one message; None for notifications (no id) and responses.
async fn handle(proxy: &Proxy, user_agent: &str, message: Value) -> Option<Value> {
    let id = message.get("id").cloned()?;
    let Some(method) = message["method"].as_str() else {
        return None; // a response to us (we never ask anything)
    };
    let params = &message["params"];
    Some(match method {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let version = VERSIONS.iter().find(|v| **v == asked).copied().unwrap_or(VERSIONS[1]);
            result(id, json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": SERVER_NAME, "title": "Tachyon to API", "version": env!("CARGO_PKG_VERSION")},
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => result(id, json!({})),
        "tools/list" => result(id, json!({"tools": tools()})),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default();
            if !["search", "read"].contains(&name) {
                return Some(error(id, -32602, &format!("unknown tool {name}")));
            }
            let (answer, failed) = tool_call(proxy, user_agent, name, &params["arguments"]).await;
            let mut content = vec![json!({"type": "text", "text": answer.text})];
            content.extend(answer.picture);
            result(id, json!({"content": content, "isError": failed}))
        }
        other => error(id, -32601, &format!("method not found: {other}")),
    })
}

/// A tool's answer: its text, and the picture (an image content item) that goes with it.
#[derive(Default)]
struct Answer {
    text: String,
    picture: Option<Value>,
}

impl From<String> for Answer {
    fn from(text: String) -> Self {
        Self { text, picture: None }
    }
}

/// Run one tool call, logged and kept in the request log: the answer, and whether it is an
/// error (told to the model as text, not as a JSON-RPC error).
async fn tool_call(proxy: &Proxy, user_agent: &str, name: &str, arguments: &Value) -> (Answer, bool) {
    let id = request_id();
    let track = proxy.track(Record::mcp(&id, user_agent, name, arguments.clone()));
    let _hangup = Hangup(track.clone());
    let started = Instant::now();
    let outcome = match tokio::time::timeout(TOOL_TIMEOUT, call(proxy, user_agent, &track, name, arguments)).await {
        Ok(outcome) => outcome,
        Err(_) => Err("this took too long and was given up".into()),
    };
    let ms = started.elapsed().as_millis();
    let (answer, failed) = match outcome {
        Ok(answer) => (answer, false),
        Err(e) => (e.into(), true),
    };
    let text = &answer.text;
    let chars = text.chars().count();
    if failed {
        log::warn!("MCP {name} [{id}] failed in {ms} ms: {text}");
    } else {
        log::info!("MCP {name} [{id}]: {chars} chars in {ms} ms");
    }
    let dumped = proxy.dump(&id, "output", &[text]);
    // The answer goes to the model too: the record keeps its own copy of an error's text.
    let error = failed.then(|| Failure { status: 0, message: text.clone(), problem: None });
    track.finish(if failed { RequestState::Error } else { RequestState::Done }, |r| {
        r.output_chars = chars;
        r.dumped = dumped;
        r.error = error;
    });
    (answer, failed)
}

/// Ends a tool call's record as disconnected when it is dropped unanswered (the client hung up);
/// one that has ended stays as it is.
struct Hangup(Track);

impl Drop for Hangup {
    fn drop(&mut self) {
        self.0.finish(RequestState::Disconnected, |_| {});
    }
}

async fn call(proxy: &Proxy, user_agent: &str, track: &Track, name: &str, arguments: &Value) -> Result<Answer, String> {
    let cfg = proxy.cfg();
    let cfg = &cfg.knowledge;
    let client = client_of(user_agent);
    let report = |source: Source, talk: Talk| {
        proxy.knowledge_call(client, source, talk);
        if talk != Talk::Start {
            let system = SystemCall { system: source.id().into(), failed: talk == Talk::Failed };
            track.update(|r| {
                if let Some(mcp) = &mut r.mcp {
                    mcp.systems.push(system);
                }
            });
        }
    };
    match name {
        "search" => {
            let args = <SearchArgs as serde::Deserialize>::deserialize(arguments).map_err(|e| format!("bad arguments: {e}"))?;
            log::info!("MCP search: {:?} sources={:?} cql={:?} jql={:?}", args.query, args.sources, args.cql, args.jql);
            knowledge::search(cfg, &proxy.files, &proxy.sharepoint, &proxy.teams, &args, &report).await.map(Answer::from)
        }
        _ => {
            let id = arguments["id"].as_str().ok_or("read needs an id (from search)")?;
            let offset = offset_of(&arguments["offset"]).ok_or("offset must be a whole number of characters (0 or more)")?;
            let original = flag_of(&arguments["original"]).ok_or("original must be true or false")?;
            log::info!("MCP read: {id} from {offset}{}", if original { " (the file itself)" } else { "" });
            let asked = Asked { id, offset, original };
            let reading = knowledge::read(cfg, &proxy.files, &proxy.sharepoint, &proxy.teams, &proxy.originals, asked, &report).await?;
            let Some(file) = reading.file else { return Ok(reading.text.into()) };
            log::info!("MCP read: {id} is handed over as a file of {} bytes", file.size);
            let picture = picture_of(client, &file).await;
            let shown = if picture.is_some() { "\nThe picture is in this result as well." } else { "" };
            Ok(Answer { text: reading.text + shown, picture })
        }
    }
}

/// The saved file as an image content item: a picture, small enough, for a client that shows it
/// to the model.
async fn picture_of(client: &str, file: &Saved) -> Option<Value> {
    let mime = file.picture.filter(|_| SHOW_PICTURES.contains(&client) && file.size <= MAX_INLINE_PICTURE)?;
    let bytes = tokio::fs::read(&file.path).await.ok()?;
    Some(json!({"type": "image", "data": base64::engine::general_purpose::STANDARD.encode(bytes), "mimeType": mime}))
}

/// `read`'s original: none is false. Models also write it as "true".
fn flag_of(value: &Value) -> Option<bool> {
    match value {
        Value::Null => Some(false),
        Value::Bool(flag) => Some(*flag),
        Value::String(text) => text.trim().to_ascii_lowercase().parse().ok(),
        _ => None,
    }
}

/// `read`'s offset: none is 0. Models also write it as "20000" or 20000.0, which must not read as
/// 0: the same first part would come back, with the same note to go on from 20000.
fn offset_of(value: &Value) -> Option<usize> {
    let whole = |number: f64| (number >= 0.0 && number.fract() == 0.0 && number < u32::MAX as f64).then_some(number as usize);
    match value {
        Value::Null => Some(0),
        Value::Number(number) => number.as_u64().map(|n| n as usize).or_else(|| number.as_f64().and_then(whole)),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

#[cfg(test)]
mod tests;
