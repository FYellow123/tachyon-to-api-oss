//! Reading one Backlog item in full: an issue with its comments, a wiki page, a document, or a
//! shared file or attachment converted to text.

use serde_json::Value;

use crate::knowledge::extract::{body_within, convert};
use crate::knowledge::read::size_text;
use crate::knowledge::search::answer;
use crate::knowledge::{encode, failed, Service};
use super::{day, get, id_of, json, plain_document, project_key, projects, Item};
use crate::config::SourceSettings;
use crate::net::ThroughProxy;

/// Comments read per issue at most (100 per request).
const MAX_COMMENT_PAGES: usize = 5;

/// The full text of an item.
pub(in crate::knowledge) async fn read(settings: &SourceSettings, item: &Item) -> Result<String, String> {
    match item {
        Item::Issue(key) => issue(settings, key).await,
        Item::Wiki(id) => wiki_page(settings, id).await,
        Item::Document(id) => document(settings, id).await,
        Item::File { project, id } => file(settings, &format!("/api/v2/projects/{}/files/{}", encode(project), encode(id))).await,
        Item::IssueAttachment { issue, id } => file(settings, &format!("/api/v2/issues/{}/attachments/{}", encode(issue), encode(id))).await,
        Item::WikiAttachment { wiki, id } => file(settings, &format!("/api/v2/wikis/{}/attachments/{}", encode(wiki), encode(id))).await,
        Item::DocumentAttachment { document, id } => {
            file(settings, &format!("/api/v2/documents/{}/attachments/{}", encode(document), encode(id))).await
        }
    }
}

async fn issue(settings: &SourceSettings, key: &str) -> Result<String, String> {
    let issue = json(settings, &format!("/api/v2/issues/{}", encode(key))).await?;
    let mut comments = Vec::new();
    let mut from: Option<u64> = None;
    for _ in 0..MAX_COMMENT_PAGES {
        let after = from.map(|id| format!("&minId={id}")).unwrap_or_default();
        let page = json(settings, &format!("/api/v2/issues/{}/comments?count=100&order=asc{after}", encode(key))).await?;
        let page = page.as_array().cloned().unwrap_or_default();
        let full = page.len() == 100;
        from = page.last().and_then(|c| c["id"].as_u64()).map(|id| id + 1);
        comments.extend(page);
        if !full {
            break;
        }
    }
    let names = |v: &Value| v.as_array().into_iter().flatten().filter_map(|x| x["name"].as_str()).collect::<Vec<_>>().join(", ");
    let mut text = format!("# {key}: {}\n", issue["summary"].as_str().unwrap_or_default());
    let facts = [
        ("Type", issue["issueType"]["name"].as_str().unwrap_or_default().to_string()),
        ("Status", issue["status"]["name"].as_str().unwrap_or_default().to_string()),
        ("Resolution", issue["resolution"]["name"].as_str().unwrap_or_default().to_string()),
        ("Priority", issue["priority"]["name"].as_str().unwrap_or_default().to_string()),
        ("Assignee", issue["assignee"]["name"].as_str().unwrap_or_default().to_string()),
        ("Created by", issue["createdUser"]["name"].as_str().unwrap_or_default().to_string()),
        ("Created", day(&issue["created"])),
        ("Updated", day(&issue["updated"])),
        ("Start", day(&issue["startDate"])),
        ("Due", day(&issue["dueDate"])),
        ("Category", names(&issue["category"])),
        ("Milestone", names(&issue["milestone"])),
        ("Versions", names(&issue["versions"])),
    ];
    for (label, value) in facts.iter().filter(|(_, v)| !v.is_empty()) {
        text.push_str(&format!("{label}: {value}\n"));
    }
    text.push_str(&format!("Link: {}/view/{key}\n", settings.url));
    let description = issue["description"].as_str().unwrap_or_default();
    if !description.trim().is_empty() {
        text.push_str(&format!("\n## Description\n{}\n", description.trim_end()));
    }
    if !comments.is_empty() {
        text.push_str(&format!("\n## Comments ({})\n", comments.len()));
        for c in &comments {
            let who = c["createdUser"]["name"].as_str().unwrap_or_default();
            let content = c["content"].as_str().unwrap_or_default().trim_end().to_string();
            let body = if content.is_empty() { changes(&c["changeLog"]) } else { content };
            if !body.is_empty() {
                text.push_str(&format!("\n### {who} {}\n{body}\n", day(&c["created"])));
            }
        }
    }
    attachments(&mut text, &issue["attachments"], |id| format!("backlog-attachment:{key}/{id}"));
    shared_files(&mut text, &issue["sharedFiles"], issue["projectId"].as_u64());
    Ok(text)
}

/// A comment that only changed fields: "status: 処理中 → 完了; assigner: …".
fn changes(log: &Value) -> String {
    let parts: Vec<String> = log
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let field = c["field"].as_str().unwrap_or_default();
            let from = c["originalValue"].as_str().unwrap_or_default();
            let to = c["newValue"].as_str().unwrap_or_default();
            // "notification:  → ": Backlog logs the notified people this way, with no values.
            (!from.is_empty() || !to.is_empty()).then(|| format!("{field}: {from} → {to}"))
        })
        .collect();
    if parts.is_empty() { String::new() } else { format!("(changed {})", parts.join("; ")) }
}

async fn wiki_page(settings: &SourceSettings, id: &str) -> Result<String, String> {
    let page = json(settings, &format!("/api/v2/wikis/{}", encode(id))).await?;
    let mut text = format!("# {}\n", page["name"].as_str().unwrap_or_default());
    let by = page["updatedUser"]["name"].as_str().unwrap_or_default();
    text.push_str(&format!("Updated: {by} {}\nLink: {}/alias/wiki/{id}\n\n", day(&page["updated"]), settings.url));
    text.push_str(page["content"].as_str().unwrap_or_default().trim_end());
    text.push('\n');
    attachments(&mut text, &page["attachments"], |a| format!("backlog-wiki-attachment:{id}/{a}"));
    shared_files(&mut text, &page["sharedFiles"], page["projectId"].as_u64());
    Ok(text)
}

async fn document(settings: &SourceSettings, id: &str) -> Result<String, String> {
    let doc = json(settings, &format!("/api/v2/documents/{}", encode(id))).await?;
    let project = match projects(settings).await {
        Ok(projects) => project_key(&projects, doc["projectId"].as_u64()),
        Err(_) => String::new(),
    };
    let mut text = format!("# {}\n", doc["title"].as_str().unwrap_or_default());
    let by = doc["updatedUser"]["name"].as_str().unwrap_or_default();
    text.push_str(&format!("Updated: {by} {}\nLink: {}/document/{project}/{id}\n\n", day(&doc["updated"]), settings.url));
    text.push_str(plain_document(doc["plain"].as_str().unwrap_or_default()).trim_end());
    text.push('\n');
    attachments(&mut text, &doc["attachments"], |a| format!("backlog-doc-attachment:{id}/{a}"));
    Ok(text)
}

fn attachments(text: &mut String, list: &Value, id: impl Fn(String) -> String) {
    let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
    if list.is_empty() {
        return;
    }
    text.push_str("\n## Attachments\n");
    for a in list {
        let size = a["size"].as_u64().map(size_text).unwrap_or_default();
        text.push_str(&format!("- {} ({}) — id {}\n", a["name"].as_str().unwrap_or_default(), size.trim_start_matches(", "), id(id_of(&a["id"]))));
    }
}

fn shared_files(text: &mut String, list: &Value, project: Option<u64>) {
    let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
    let Some(project) = project.filter(|_| !list.is_empty()) else { return };
    text.push_str("\n## Shared files\n");
    for f in list {
        let path = format!("{}{}", f["dir"].as_str().unwrap_or("/"), f["name"].as_str().unwrap_or_default());
        text.push_str(&format!("- {path} — id backlog-file:{project}/{}\n", id_of(&f["id"])));
    }
}

/// A file (shared file or attachment), converted to text.
async fn file(settings: &SourceSettings, path: &str) -> Result<String, String> {
    let response = get(settings, path).send_through_proxy().await.map_err(|e| failed(Service::Backlog, e).to_string())?;
    let status = response.status();
    if status.as_u16() == 404 {
        return Err("not found on Backlog (or the user may not see it)".into());
    }
    if !status.is_success() {
        return Err(answer(Service::Backlog, response).await.err().unwrap_or_default());
    }
    let disposition = response.headers().get("content-disposition").and_then(|v| v.to_str().ok());
    let name = disposition.and_then(file_name).unwrap_or_else(|| "file".into());
    let (bytes, mime) = body_within(Service::Backlog, response).await?;
    let text = convert(name.clone(), mime, bytes).await?;
    Ok(format!("# {name}\n\n{text}"))
}

/// The file name of a Content-Disposition header (`filename*=UTF-8''…` first).
pub(super) fn file_name(header: &str) -> Option<String> {
    let parts: Vec<&str> = header.split(';').map(str::trim).collect();
    let encoded = parts.iter().find_map(|p| p.strip_prefix("filename*=")).and_then(|v| v.trim_matches('"').rsplit("''").next());
    if let Some(encoded) = encoded {
        return Some(percent_encoding::percent_decode_str(encoded).decode_utf8_lossy().to_string());
    }
    parts.iter().find_map(|p| p.strip_prefix("filename=")).map(|v| v.trim_matches('"').to_string()).filter(|v| !v.is_empty())
}
