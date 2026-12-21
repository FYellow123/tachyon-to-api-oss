//! Searching Backlog: issues and each project's wiki by keyword, documents, and shared files by
//! name from the file lists walked folder by folder (kept for KEEP_FOR). The query may hold
//! filters: project:KEY, status:open (or a status name), assignee:me (or a name).

use std::sync::{Arc, LazyLock};

use futures_util::future::BoxFuture;
use futures_util::{stream, FutureExt, StreamExt};
use serde_json::Value;

use crate::knowledge::read::size_text;
use crate::knowledge::search::{clip, showing, squash};
use crate::knowledge::{encode, encode_path};
use super::{day, id_of, json, keep, kept, plain_document, project_key, projects, Project, Shelf};
use crate::config::SourceSettings;

/// Folders listed per project at most (each is one request).
const MAX_FOLDERS: usize = 150;
const PARALLEL: usize = 6;
const EXCERPT_CHARS: usize = 240;

#[derive(Debug, Clone)]
struct SharedFile {
    id: u64,
    path: String,
    size: u64,
}

struct FileList {
    files: Vec<SharedFile>,
    /// False: MAX_FOLDERS was reached before every folder was listed.
    complete: bool,
}

/// Run `futures`, PARALLEL at a time. Boxed: closures that borrow inside a stream of futures
/// trip the compiler's `Send` check in the axum handler ("FnOnce is not general enough").
async fn parallel<'a, T: Send + 'a>(futures: Vec<BoxFuture<'a, T>>) -> Vec<T> {
    stream::iter(futures).buffer_unordered(PARALLEL).collect().await
}

static FILES: LazyLock<Shelf<FileList>> = LazyLock::new(Default::default);

/// Search issues, wiki pages, documents and shared files at once. Filters in the query (see
/// `Query`) narrow the projects for all of them, and status / assignee the issues alone.
pub(in crate::knowledge) async fn search(settings: &SourceSettings, query: &str, limit: u64) -> Result<String, String> {
    let all = projects(settings).await?;
    let query = Query::parse(query);
    let projects: Vec<Project> = chosen(&all, &query)?.into_iter().cloned().collect();
    let terms: Vec<String> = query.keyword.split_whitespace().map(str::to_lowercase).collect();
    let others = !query.keyword.is_empty() && !query.issues_only();
    let keyword = query.keyword.as_str();
    let (issues, wiki, documents, files) = tokio::join!(
        issues(settings, &projects, &query, limit),
        async { if others { wiki(settings, &projects, keyword, &terms, limit).await } else { Ok(String::new()) } },
        async { if others { documents(settings, &projects, keyword, &terms, limit).await } else { Ok(String::new()) } },
        async { if others { files(settings, &projects, &terms, limit).await } else { Ok(String::new()) } },
    );
    let mut text = String::from("## Backlog\n");
    for (title, part) in [("Issues", issues), ("Wiki", wiki), ("Documents", documents), ("Shared files (by name)", files)] {
        match part {
            Ok(section) => text.push_str(&section),
            Err(e) => {
                log::warn!("MCP search: Backlog {title} failed ({e})");
                text.push_str(&format!("### {title}\nThe search failed: {e}\n"));
            }
        }
    }
    if !others {
        text.push_str(if query.keyword.is_empty() {
            "(Wiki pages, documents and shared files need keywords: not searched.)\n"
        } else {
            "(status: and assignee: filter issues only: wiki pages, documents and shared files were not searched.)\n"
        });
    }
    Ok(text)
}

async fn issues(settings: &SourceSettings, projects: &[Project], query: &Query, limit: u64) -> Result<String, String> {
    let chosen: Vec<&Project> = projects.iter().collect();
    let mut params = issue_filters(settings, &chosen, query, !query.projects.is_empty()).await?;
    if !query.keyword.is_empty() {
        params.push_str(&format!("&keyword={}", encode(&query.keyword)));
    }
    let (list_path, count_path) =
        (format!("/api/v2/issues?count={limit}&sort=updated&order=desc{params}"), format!("/api/v2/issues/count?{}", params.trim_start_matches('&')));
    let (list, count) = tokio::join!(json(settings, &list_path), json(settings, &count_path));
    let list = list?;
    let items = list.as_array().map(Vec::as_slice).unwrap_or_default();
    let total = count.ok().and_then(|c| c["count"].as_u64()).unwrap_or(items.len() as u64);
    let mut text = format!("### Issues — {total}{}{}\n", showing(total, items.len()), query.described());
    for (i, issue) in items.iter().enumerate() {
        let key = issue["issueKey"].as_str().unwrap_or_default();
        let facts: Vec<&str> =
            [&issue["status"]["name"], &issue["issueType"]["name"], &issue["assignee"]["name"]].iter().filter_map(|v| v.as_str()).collect();
        let summary = issue["summary"].as_str().unwrap_or_default();
        text.push_str(&format!("{}. {key} {summary} — {} · updated {}\n", i + 1, facts.join(" · "), day(&issue["updated"])));
        text.push_str(&format!("   id: backlog:{key} · {}/view/{key}\n", settings.url));
        let description = clip(&squash(issue["description"].as_str().unwrap_or_default()), EXCERPT_CHARS / 2);
        if !description.is_empty() {
            text.push_str(&format!("   {description}\n"));
        }
    }
    Ok(text)
}

/// What a Backlog query asks for: keywords, and filters written into it like Bitbucket's
/// (`project:KEY`, `status:open` or a status name, `assignee:me` or a name).
#[derive(Debug, Default, PartialEq)]
struct Query {
    keyword: String,
    projects: Vec<String>,
    status: Option<String>,
    assignee: Option<String>,
}

impl Query {
    fn parse(query: &str) -> Self {
        let mut q = Query::default();
        let mut words = Vec::new();
        for word in query.split_whitespace() {
            let (name, value) = word.split_once(':').unwrap_or(("", word));
            match (name.to_ascii_lowercase().as_str(), value) {
                ("project", v) if !v.is_empty() => q.projects.extend(v.split(',').filter(|p| !p.is_empty()).map(str::to_ascii_uppercase)),
                ("status", v) if !v.is_empty() => q.status = Some(v.to_string()),
                ("assignee", v) if !v.is_empty() => q.assignee = Some(v.to_string()),
                _ => words.push(word),
            }
        }
        q.keyword = words.join(" ");
        q
    }

    /// Status and assignee belong to issues only.
    fn issues_only(&self) -> bool {
        self.status.is_some() || self.assignee.is_some()
    }

    fn described(&self) -> String {
        let mut parts = Vec::new();
        if !self.projects.is_empty() {
            parts.push(format!("project {}", self.projects.join(", ")));
        }
        if let Some(status) = &self.status {
            parts.push(format!("status {status}"));
        }
        if let Some(assignee) = &self.assignee {
            parts.push(format!("assignee {assignee}"));
        }
        if parts.is_empty() { String::new() } else { format!(" ({})", parts.join(", ")) }
    }
}

/// Status filters that mean "not done yet".
const OPEN_STATUS: &[&str] = &["open", "unresolved", "notclosed", "未完了"];
/// Backlog's own "done" status (projects may rename it, but not change its id).
const CLOSED_STATUS_ID: u64 = 4;

/// The projects a query names (all of the user's when it names none).
fn chosen<'a>(projects: &'a [Project], query: &Query) -> Result<Vec<&'a Project>, String> {
    if query.projects.is_empty() {
        return Ok(projects.iter().collect());
    }
    query
        .projects
        .iter()
        .map(|key| {
            projects.iter().find(|p| p.key.eq_ignore_ascii_case(key)).ok_or_else(|| {
                let keys: Vec<&str> = projects.iter().map(|p| p.key.as_str()).collect();
                format!("no Backlog project {key} among the user's: {}", keys.join(", "))
            })
        })
        .collect()
}

/// The issue search's filters as query parameters: projectId[], statusId[], assigneeId[].
async fn issue_filters(settings: &SourceSettings, projects: &[&Project], query: &Query, named: bool) -> Result<String, String> {
    let mut params = String::new();
    if named {
        for p in projects {
            params.push_str(&format!("&projectId[]={}", p.id));
        }
    }
    if let Some(wanted) = &query.status {
        let lists = parallel(projects.iter().map(|p| { let path = format!("/api/v2/projects/{}/statuses", p.id); async move { json(settings, &path).await }.boxed() }).collect()).await;
        let statuses: Vec<Value> = lists.into_iter().filter_map(Result::ok).flat_map(|l| l.as_array().cloned().unwrap_or_default()).collect();
        let open = OPEN_STATUS.iter().any(|o| o.eq_ignore_ascii_case(wanted));
        let mut ids: Vec<u64> = statuses
            .iter()
            .filter(|s| {
                let name = s["name"].as_str().unwrap_or_default();
                if open { s["id"].as_u64() != Some(CLOSED_STATUS_ID) && name != "完了" } else { name.eq_ignore_ascii_case(wanted) }
            })
            .filter_map(|s| s["id"].as_u64())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            let mut names: Vec<&str> = statuses.iter().filter_map(|s| s["name"].as_str()).collect();
            names.sort_unstable();
            names.dedup();
            return Err(format!("no Backlog status {wanted:?}: use status:open (not done) or one of {}", names.join(", ")));
        }
        for id in ids {
            params.push_str(&format!("&statusId[]={id}"));
        }
    }
    if let Some(wanted) = &query.assignee {
        let ids: Vec<u64> = if wanted.eq_ignore_ascii_case("me") {
            vec![json(settings, "/api/v2/users/myself").await?["id"].as_u64().ok_or("Backlog did not say who the user is")?]
        } else {
            let lists = parallel(projects.iter().map(|p| { let path = format!("/api/v2/projects/{}/users", p.id); async move { json(settings, &path).await }.boxed() }).collect()).await;
            let wanted = wanted.to_lowercase();
            let mut ids: Vec<u64> = lists
                .into_iter()
                .filter_map(Result::ok)
                .flat_map(|l| l.as_array().cloned().unwrap_or_default())
                .filter(|u| {
                    let name = u["name"].as_str().unwrap_or_default().to_lowercase();
                    let user = u["userId"].as_str().unwrap_or_default().to_lowercase();
                    name.contains(&wanted) || user == wanted
                })
                .filter_map(|u| u["id"].as_u64())
                .collect();
            ids.sort_unstable();
            ids.dedup();
            ids
        };
        if ids.is_empty() {
            return Err(format!("no Backlog user matches {wanted:?} in these projects (assignee:me for the user)"));
        }
        for id in ids {
            params.push_str(&format!("&assigneeId[]={id}"));
        }
    }
    Ok(params)
}

/// Every project's wiki is searched on its own; the hits are merged, newest first.
async fn wiki(settings: &SourceSettings, projects: &[Project], query: &str, terms: &[String], limit: u64) -> Result<String, String> {
    let q = encode(query);
    let searches = projects
        .iter()
        .filter(|p| p.wiki)
        .map(|p| {
            let path = format!("/api/v2/wikis?projectIdOrKey={}&keyword={q}", p.id);
            async move { json(settings, &path).await }.boxed()
        })
        .collect();
    let results: Vec<Result<Value, String>> = parallel(searches).await;
    let mut pages = Vec::new();
    let mut errors = Vec::new();
    for result in results {
        match result {
            Ok(list) => pages.extend(list.as_array().cloned().unwrap_or_default()),
            Err(e) => errors.push(e),
        }
    }
    if pages.is_empty() && let Some(e) = errors.into_iter().next() {
        return Err(e);
    }
    pages.sort_by(|a, b| b["updated"].as_str().cmp(&a["updated"].as_str()));
    let total = pages.len();
    let mut text = format!("### Wiki — {total}{}\n", showing(total as u64, total.min(limit as usize)));
    for (i, page) in pages.iter().take(limit as usize).enumerate() {
        let id = id_of(&page["id"]);
        let project = project_key(projects, page["projectId"].as_u64());
        text.push_str(&format!("{}. {} — {project} · updated {}\n", i + 1, page["name"].as_str().unwrap_or_default(), day(&page["updated"])));
        text.push_str(&format!("   id: backlog-wiki:{id} · {}/alias/wiki/{id}\n", settings.url));
        let excerpt = excerpt(page["content"].as_str().unwrap_or_default(), terms);
        if !excerpt.is_empty() {
            text.push_str(&format!("   {excerpt}\n"));
        }
    }
    Ok(text)
}

async fn documents(settings: &SourceSettings, projects: &[Project], query: &str, terms: &[String], limit: u64) -> Result<String, String> {
    let ids: Vec<String> = projects.iter().filter(|p| p.documents).map(|p| format!("projectId[]={}", p.id)).collect();
    if ids.is_empty() {
        return Ok("### Documents — none of the user's projects uses documents\n".into());
    }
    let path = format!("/api/v2/documents?{}&keyword={}&count={limit}&offset=0", ids.join("&"), encode(query));
    let list = json(settings, &path).await?;
    let docs = list.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut text = format!("### Documents — {}\n", docs.len());
    for (i, doc) in docs.iter().enumerate() {
        let id = id_of(&doc["id"]);
        let project = project_key(projects, doc["projectId"].as_u64());
        text.push_str(&format!("{}. {} — {project} · updated {}\n", i + 1, doc["title"].as_str().unwrap_or_default(), day(&doc["updated"])));
        text.push_str(&format!("   id: backlog-doc:{id} · {}/document/{project}/{id}\n", settings.url));
        let excerpt = excerpt(&plain_document(doc["plain"].as_str().unwrap_or_default()), terms);
        if !excerpt.is_empty() {
            text.push_str(&format!("   {excerpt}\n"));
        }
    }
    Ok(text)
}

/// Shared files whose path holds every word of the query.
async fn files(settings: &SourceSettings, projects: &[Project], terms: &[String], limit: u64) -> Result<String, String> {
    let lists = parallel(projects.iter().filter(|p| p.files).map(|p| async move { (p, file_list(settings, p.id).await) }.boxed()).collect()).await;
    let mut found = Vec::new();
    let mut incomplete = Vec::new();
    let mut errors = Vec::new();
    for (project, list) in lists {
        match list {
            Ok(list) => {
                if !list.complete {
                    incomplete.push(project.key.clone());
                }
                let matching = list.files.iter().filter(|f| {
                    let path = f.path.to_lowercase();
                    terms.iter().all(|t| path.contains(t.as_str()))
                });
                found.extend(matching.map(|f| (project, f.clone())));
            }
            Err(e) => errors.push(e),
        }
    }
    if found.is_empty() && let Some(e) = errors.into_iter().next() {
        return Err(e);
    }
    let total = found.len();
    let mut text = format!("### Shared files (by name) — {total}{}\n", showing(total as u64, total.min(limit as usize)));
    for (i, (project, file)) in found.iter().take(limit as usize).enumerate() {
        text.push_str(&format!("{}. {} — {}{}\n", i + 1, file.path, project.key, size_text(file.size)));
        text.push_str(&format!("   id: backlog-file:{}/{} · {}/file/{}{}\n", project.id, file.id, settings.url, project.key, file.path));
    }
    if !incomplete.is_empty() {
        text.push_str(&format!("(Only the first {MAX_FOLDERS} folders of {} were looked through.)\n", incomplete.join(", ")));
    }
    Ok(text)
}

/// A project's shared files, folder by folder.
async fn file_list(settings: &SourceSettings, project: u64) -> Result<Arc<FileList>, String> {
    let key = format!("{}|{}|{project}", settings.url, settings.token);
    if let Some(list) = kept(&FILES, &key) {
        return Ok(list);
    }
    let mut files = Vec::new();
    let mut folders = vec!["/".to_string()];
    let mut asked = 0;
    while !folders.is_empty() && asked < MAX_FOLDERS {
        let take = folders.len().min(MAX_FOLDERS - asked);
        let batch: Vec<String> = folders.drain(..take).collect();
        asked += batch.len();
        let listings = parallel(
            batch
                .into_iter()
                .map(|folder| {
                    let path = format!("/api/v2/projects/{project}/files/metadata/{}", encode_path(&folder));
                    async move { (folder, json(settings, &path).await) }.boxed()
                })
                .collect(),
        )
        .await;
        for (folder, listing) in listings {
            for entry in listing?.as_array().into_iter().flatten() {
                let name = entry["name"].as_str().unwrap_or_default();
                if entry["type"] == "directory" {
                    folders.push(format!("{folder}{name}/"));
                } else if let Some(id) = entry["id"].as_u64() {
                    files.push(SharedFile { id, path: format!("{folder}{name}"), size: entry["size"].as_u64().unwrap_or(0) });
                }
            }
        }
    }
    let list = Arc::new(FileList { files, complete: folders.is_empty() });
    keep(&FILES, key, list.clone());
    Ok(list)
}

/// Up to EXCERPT_CHARS characters around the first word of the query found in `text`.
pub(super) fn excerpt(text: &str, terms: &[String]) -> String {
    let flat = squash(text);
    if flat.is_empty() {
        return flat;
    }
    let lower = flat.to_lowercase();
    // Lower-casing can change byte lengths (rarely); then the search is case-sensitive.
    let haystack = if lower.len() == flat.len() { &lower } else { &flat };
    let at = terms.iter().filter_map(|t| haystack.find(t.as_str())).min().unwrap_or(0);
    let start = haystack[..at].chars().count().saturating_sub(60); // `at` is an offset in `haystack`
    let part = clip(&flat.chars().skip(start).collect::<String>(), EXCERPT_CHARS);
    if start > 0 { format!("…{part}") } else { part }
}
