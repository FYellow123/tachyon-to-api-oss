//! Backlog (Nulab) at the company: issues, wiki pages, documents and shared files, through API v2
//! with an API key (`apiKey` query parameter, see `knowledge::request`). Measured on
//! example.backlog.com, 2026-11-05: 13 projects (11 with a wiki), no project uses Git; a
//! keyword search over issues takes about 5 s, a project's wiki search under 0.1 s.
//!
//! The API has no code search and no search over shared files: those are matched by name, from a
//! file list the app walks and keeps for a while.

mod read;
mod search;

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use regex::Regex;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::search::get_json;
use super::{request, Auth, Service};
use app_shared::knowledge::SourceSettings;

pub(super) use read::read;
pub(super) use search::search;

/// How long the project list and the shared file lists are kept.
const KEEP_FOR: Duration = Duration::from_secs(30 * 60);

/// What `read` reads in Backlog (ids `backlog:KEY-1`, `backlog-wiki:<id>`, …).
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Item {
    Issue(String),
    Wiki(String),
    Document(String),
    File { project: String, id: String },
    IssueAttachment { issue: String, id: String },
    WikiAttachment { wiki: String, id: String },
    DocumentAttachment { document: String, id: String },
}

impl Item {
    /// What of the id becomes a part of the path a request goes to.
    pub(super) fn path_parts(&self) -> Vec<&str> {
        match self {
            Item::Issue(a) | Item::Wiki(a) | Item::Document(a) => vec![a],
            Item::File { project: a, id: b }
            | Item::IssueAttachment { issue: a, id: b }
            | Item::WikiAttachment { wiki: a, id: b }
            | Item::DocumentAttachment { document: a, id: b } => vec![a, b],
        }
    }
}

/// An id's kind and the rest after the colon: `backlog-wiki` + `123`.
pub(super) fn parse(kind: &str, rest: &str) -> Option<Item> {
    let rest = rest.trim().trim_matches('/');
    if rest.is_empty() {
        return None;
    }
    let pair = |text: &str| text.rsplit_once('/').map(|(a, b)| (a.to_string(), b.to_string())).filter(|(a, b)| !a.is_empty() && !b.is_empty());
    Some(match kind {
        "backlog" => Item::Issue(rest.to_ascii_uppercase()),
        "backlog-wiki" => Item::Wiki(rest.into()),
        "backlog-doc" => Item::Document(rest.into()),
        "backlog-file" => pair(rest).map(|(project, id)| Item::File { project, id })?,
        "backlog-attachment" => pair(rest).map(|(issue, id)| Item::IssueAttachment { issue: issue.to_ascii_uppercase(), id })?,
        "backlog-wiki-attachment" => pair(rest).map(|(wiki, id)| Item::WikiAttachment { wiki, id })?,
        "backlog-doc-attachment" => pair(rest).map(|(document, id)| Item::DocumentAttachment { document, id })?,
        _ => return None,
    })
}

/// A link's path under the space: /view/KEY-1, /alias/wiki/123, /document/PROJ/<id>.
pub(super) fn parse_link(path: &str) -> Option<Item> {
    let path = path.trim_end_matches('/');
    if let Some(key) = path.strip_prefix("/view/") {
        return Some(Item::Issue(key.split('#').next()?.to_ascii_uppercase()));
    }
    if let Some(id) = path.strip_prefix("/alias/wiki/") {
        return Some(Item::Wiki(id.into()));
    }
    let rest = path.strip_prefix("/document/")?;
    let (_, id) = rest.split_once('/')?;
    (!id.is_empty()).then(|| Item::Document(id.into()))
}

fn get(settings: &SourceSettings, path: &str) -> reqwest::RequestBuilder {
    request(Service::Backlog, reqwest::Method::GET, &format!("{}{path}", settings.url), Auth::Token(&settings.token))
        .header("Accept", "application/json")
}

async fn json(settings: &SourceSettings, path: &str) -> Result<Value, String> {
    get_json(Service::Backlog, settings, &format!("{}{path}", settings.url)).await
}

#[derive(Debug, Clone)]
struct Project {
    id: u64,
    key: String,
    wiki: bool,
    documents: bool,
    files: bool,
}

/// Kept lists, by space url + key (another key may see other projects).
type Shelf<T> = Mutex<HashMap<String, (Instant, Arc<T>)>>;
static PROJECTS: LazyLock<Shelf<Vec<Project>>> = LazyLock::new(Default::default);

fn kept<T>(cache: &Shelf<T>, key: &str) -> Option<Arc<T>> {
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|_, (at, _)| at.elapsed() < KEEP_FOR);
    cache.get(key).map(|(_, value)| value.clone())
}

fn keep<T>(cache: &Shelf<T>, key: String, value: Arc<T>) {
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(key, (Instant::now(), value));
}

/// The projects the user is in (not archived).
async fn projects(settings: &SourceSettings) -> Result<Arc<Vec<Project>>, String> {
    let key = format!("{}|{}", settings.url, settings.token);
    if let Some(projects) = kept(&PROJECTS, &key) {
        return Ok(projects);
    }
    let list = json(settings, "/api/v2/projects?archived=false").await?;
    let projects: Vec<Project> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            Some(Project {
                id: p["id"].as_u64()?,
                key: p["projectKey"].as_str().unwrap_or_default().to_string(),
                wiki: p["useWiki"].as_bool().unwrap_or(false),
                documents: p["useDocument"].as_bool().unwrap_or(false),
                files: p["useFileSharing"].as_bool().unwrap_or(false),
            })
        })
        .collect();
    let projects = Arc::new(projects);
    keep(&PROJECTS, key, projects.clone());
    Ok(projects)
}

fn project_key(projects: &[Project], id: Option<u64>) -> String {
    projects.iter().find(|p| Some(p.id) == id).map(|p| p.key.clone()).unwrap_or_default()
}

/// A document's `plain` text without the editor's leftovers: `[text]{.textStyle color=""}` spans,
/// `[link](url){.backlog}` link classes, `{#JmX}` heading anchors, and characters written as
/// `&#12288;` (the ideographic space).
fn plain_document(text: &str) -> String {
    static SPAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]\n]*)\]\{\.[A-Za-z][^}\n]*\}").expect("span pattern"));
    static LINK_CLASS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\)\{\.[A-Za-z][^}\n]*\}").expect("link class pattern"));
    static ANCHOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" ?\{#[A-Za-z0-9_-]+\}").expect("anchor pattern"));
    static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&#(x[0-9A-Fa-f]{1,6}|[0-9]{1,7});").expect("entity pattern"));
    let text = SPAN.replace_all(text, "$1");
    let text = LINK_CLASS.replace_all(&text, ")");
    let text = ANCHOR.replace_all(&text, "");
    ENTITY
        .replace_all(&text, |c: &regex::Captures<'_>| {
            let code = &c[1];
            let number = match code.strip_prefix('x') {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => code.parse().ok(),
            };
            number.and_then(char::from_u32).map(String::from).unwrap_or_else(|| c[0].to_string())
        })
        .into_owned()
}

/// Backlog ids are numbers, document ids strings.
fn id_of(value: &Value) -> String {
    match value {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}

fn day(value: &Value) -> String {
    value.as_str().map(|d| d.chars().take(10).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests;
