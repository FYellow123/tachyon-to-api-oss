//! Fetching one item's full text from Confluence (page, comment or attachment, also found by a
//! /display/ link's space and title), Jira (jira.rs; attachments here), Bitbucket (bitbucket.rs)
//! and Backlog (backlog.rs).

use super::{bitbucket, jira, size_text, Target};
use crate::config;
use crate::knowledge::backlog;
use crate::knowledge::extract::{body_within, convert, html_to_markdown, MAX_DOWNLOAD};
use crate::knowledge::search::{answer, get_json};
use crate::knowledge::{encode, failed, request, Auth, Service};
use crate::net::ThroughProxy;

/// Child pages listed for a Confluence page.
const MAX_CHILD_PAGES: usize = 200;
/// Comments listed for a Confluence page.
const MAX_COMMENTS: usize = 50;

pub(super) async fn fetch(settings: &config::SourceSettings, target: &Target) -> Result<String, String> {
    match target {
        Target::Confluence(id) => confluence(settings, id).await,
        Target::ConfluenceTitle { space, title, day } => {
            let id = confluence_by_title(settings, space, title, day.as_deref()).await?;
            confluence(settings, &id).await
        }
        Target::Jira(key) => jira::issue(settings, key).await,
        Target::JiraAttachment(id) => jira_attachment(settings, id).await,
        Target::Bitbucket { project, repo, what } => bitbucket::fetch(settings, project, repo, what).await,
        Target::Backlog(item) => backlog::read(settings, item).await,
    }
}

/// The id of the page (or of the blog post of `day`) titled `title` in the space `space`.
async fn confluence_by_title(settings: &config::SourceSettings, space: &str, title: &str, day: Option<&str>) -> Result<String, String> {
    let kind = match day {
        Some(day) => format!("blogpost&postingDay={}", encode(day)),
        None => "page".into(),
    };
    let url = format!("{}/rest/api/content?spaceKey={}&title={}&type={kind}&limit=1", settings.url, encode(space), encode(title));
    let found = get_json(Service::Confluence, settings, &url).await?;
    found["results"][0]["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no Confluence page titled {title:?} in the space {space} (or the user may not see it)"))
}

async fn confluence(settings: &config::SourceSettings, id: &str) -> Result<String, String> {
    let expand = "body.view,space,version,ancestors,container,extensions,children.attachment,metadata.labels";
    let url = format!("{}/rest/api/content/{}?expand={expand}", settings.url, encode(id));
    let content = get_json(Service::Confluence, settings, &url).await?;
    let title = content["title"].as_str().unwrap_or_default();
    let link = format!("{}{}", settings.url, content["_links"]["webui"].as_str().unwrap_or_default());
    let space = content["space"]["name"].as_str().unwrap_or_default();
    if content["type"] == "attachment" {
        let download = content["_links"]["download"].as_str().ok_or("Confluence gave no download link")?;
        let size = content["extensions"]["fileSize"].as_u64().unwrap_or(0) as usize;
        if size > MAX_DOWNLOAD {
            return Err(format!("{title} is too big to read ({} MB)", size / 1_048_576));
        }
        let mime = content["extensions"]["mediaType"].as_str().map(str::to_string);
        let (bytes, _) = download_bytes(Service::Confluence, settings, &format!("{}{download}", settings.url)).await?;
        let text = convert(title.to_string(), mime, bytes).await?;
        let container = &content["container"];
        let mut head = format!("# {title}\n");
        if let Some(page) = container["title"].as_str() {
            head.push_str(&format!("Attachment of: {page} (confluence:{})", container["id"].as_str().unwrap_or_default()));
            if !space.is_empty() {
                head.push_str(&format!(" · space {space}"));
            }
            head.push('\n');
        }
        return Ok(format!("{head}Link: {link}\n\n{text}"));
    }
    let mut text = format!("# {title}\n");
    let path: Vec<&str> = content["ancestors"].as_array().into_iter().flatten().filter_map(|a| a["title"].as_str()).collect();
    if !space.is_empty() {
        text.push_str(&format!("Space: {space}"));
        if !path.is_empty() {
            text.push_str(&format!(" · Path: {}", path.join(" › ")));
        }
        text.push('\n');
    }
    let version = &content["version"];
    if let Some(number) = version["number"].as_u64() {
        let by = version["by"]["displayName"].as_str().unwrap_or_default();
        let when = version["when"].as_str().map(|w| w.chars().take(10).collect::<String>()).unwrap_or_default();
        text.push_str(&format!("Version {number}, {by} {when}\n"));
    }
    let labels: Vec<&str> = content["metadata"]["labels"]["results"].as_array().into_iter().flatten().filter_map(|l| l["name"].as_str()).collect();
    if !labels.is_empty() {
        text.push_str(&format!("Labels: {}\n", labels.join(", ")));
    }
    text.push_str(&format!("Link: {link}\n\n"));
    text.push_str(&html_to_markdown(content["body"]["view"]["value"].as_str().unwrap_or_default()));

    let attachments = content["children"]["attachment"]["results"].as_array().map(Vec::as_slice).unwrap_or_default();
    if !attachments.is_empty() {
        text.push_str("\n## Attachments\n");
        for a in attachments {
            let size = a["extensions"]["fileSize"].as_u64().map(size_text).unwrap_or_default();
            text.push_str(&format!(
                "- {} ({}{size}) — id confluence:{}\n",
                a["title"].as_str().unwrap_or_default(),
                a["extensions"]["mediaType"].as_str().unwrap_or("file"),
                a["id"].as_str().unwrap_or_default()
            ));
        }
    }
    // The pages under this one: the way down a page tree.
    if content["type"] == "page" {
        let url = format!("{}/rest/api/content/{}/child/page?limit={MAX_CHILD_PAGES}", settings.url, encode(id));
        if let Ok(children) = get_json(Service::Confluence, settings, &url).await {
            let list = children["results"].as_array().map(Vec::as_slice).unwrap_or_default();
            if !list.is_empty() {
                text.push_str(&format!("\n## Child pages ({})\n", list.len()));
                for child in list {
                    text.push_str(&format!(
                        "- {} — id confluence:{}\n",
                        child["title"].as_str().unwrap_or_default(),
                        child["id"].as_str().unwrap_or_default()
                    ));
                }
                if children["_links"]["next"].is_string() {
                    text.push_str(&format!("(Only the first {MAX_CHILD_PAGES} child pages are listed.)\n"));
                }
            }
        }
    }
    // Comments carry decisions too; a page without any is common.
    if content["type"] != "comment" {
        let url = format!("{}/rest/api/content/{}/child/comment?expand=body.view,history&depth=all&limit={MAX_COMMENTS}", settings.url, encode(id));
        if let Ok(comments) = get_json(Service::Confluence, settings, &url).await {
            let list = comments["results"].as_array().map(Vec::as_slice).unwrap_or_default();
            if !list.is_empty() {
                text.push_str(&format!("\n## Comments ({})\n", list.len()));
                for c in list {
                    let who = c["history"]["createdBy"]["displayName"].as_str().unwrap_or_default();
                    let when = c["history"]["createdDate"].as_str().map(|w| w.chars().take(10).collect::<String>()).unwrap_or_default();
                    text.push_str(&format!("\n### {who} {when}\n"));
                    text.push_str(&html_to_markdown(c["body"]["view"]["value"].as_str().unwrap_or_default()));
                }
                if comments["_links"]["next"].is_string() {
                    text.push_str(&format!("\n(Only the first {MAX_COMMENTS} comments are listed.)\n"));
                }
            }
        }
    }
    Ok(text)
}

async fn jira_attachment(settings: &config::SourceSettings, id: &str) -> Result<String, String> {
    let url = format!("{}/rest/api/2/attachment/{}", settings.url, encode(id));
    let meta = get_json(Service::Jira, settings, &url).await?;
    let name = meta["filename"].as_str().unwrap_or("attachment").to_string();
    let size = meta["size"].as_u64().unwrap_or(0) as usize;
    if size > MAX_DOWNLOAD {
        return Err(format!("{name} is too big to read ({} MB)", size / 1_048_576));
    }
    let content = meta["content"].as_str().ok_or("Jira gave no download link")?;
    let (bytes, _) = download_bytes(Service::Jira, settings, content).await?;
    let text = convert(name.clone(), meta["mimeType"].as_str().map(str::to_string), bytes).await?;
    Ok(format!("# {name}\n\n{text}"))
}

/// A file that must be there: its bytes and content type (see download).
async fn download_bytes(service: Service, settings: &config::SourceSettings, url: &str) -> Result<(Vec<u8>, Option<String>), String> {
    download(service, settings, url).await?.ok_or_else(|| format!("not found on {}", service.label()))
}

/// A file's bytes and content type, within MAX_DOWNLOAD (None: there is no such file); follows
/// a few redirects on the same host.
pub(super) async fn download(service: Service, settings: &config::SourceSettings, url: &str) -> Result<Option<(Vec<u8>, Option<String>)>, String> {
    let mut url = url::Url::parse(url).map_err(|e| format!("bad download link ({e})"))?;
    for _ in 0..4 {
        let response = request(service, reqwest::Method::GET, url.as_str(), Auth::Token(&settings.token))
            .send_through_proxy()
            .await
            .map_err(|e| failed(service, e).to_string())?;
        let status = response.status();
        if status.is_redirection() {
            let next = response.headers().get("location").and_then(|v| v.to_str().ok()).and_then(|l| url.join(l).ok());
            match next {
                // The token goes with the request: never from https on to plain http.
                Some(next)
                    if next.host_str() == url.host_str()
                        && (next.scheme() == "https" || next.origin() == url.origin())
                        && !next.path().contains("login") =>
                {
                    url = next;
                    continue;
                }
                _ => return Err(format!("{} sent the download to a login page (is the token still accepted?)", service.label())),
            }
        }
        if status.as_u16() == 404 {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(answer(service, response).await.err().unwrap_or_default());
        }
        return body_within(service, response).await.map(Some);
    }
    Err("too many redirects".into())
}
