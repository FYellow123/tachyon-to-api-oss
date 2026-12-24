//! Searching one connected system: Confluence (CQL siteSearch), Jira (JQL) and Bitbucket's code
//! search, each turned into its section of the answer (Backlog: backlog.rs).

use serde_json::json;

use super::{answer, clip, get_json, rejected, showing, squash, EXCERPT_CHARS};
use crate::config;
use crate::knowledge::{encode, failed, request, Auth, Service};
use crate::net::ThroughProxy;

pub(super) async fn search_one(service: Service, settings: &config::SourceSettings, query: &str, limit: u64) -> Result<String, String> {
    match service {
        Service::Confluence => confluence(settings, query, limit).await,
        Service::Jira => jira(settings, query, limit).await,
        Service::Bitbucket => bitbucket(settings, query, limit).await,
        Service::Backlog => crate::knowledge::backlog::search(settings, query, limit).await,
    }
}

async fn confluence(settings: &config::SourceSettings, cql: &str, limit: u64) -> Result<String, String> {
    let url = format!("{}/rest/api/search?cql={}&limit={limit}&excerpt=highlight", settings.url, encode(cql));
    let body = get_json(Service::Confluence, settings, &url).await?;
    let results = body["results"].as_array().map(Vec::as_slice).unwrap_or_default();
    let total = body["totalSize"].as_u64().unwrap_or(results.len() as u64);
    let mut text = format!("## Confluence — {total} result(s){}\n", showing(total, results.len()));
    for (i, r) in results.iter().enumerate() {
        let content = &r["content"];
        let kind = content["type"].as_str().unwrap_or("content");
        let title = unescape_html(&unhighlight(r["title"].as_str().or(content["title"].as_str()).unwrap_or_default()));
        let space = r["resultGlobalContainer"]["title"].as_str().unwrap_or_default();
        let date = r["lastModified"].as_str().map(|d| d.chars().take(10).collect::<String>()).unwrap_or_default();
        let link = r["url"].as_str().map(|u| format!("{}{u}", settings.url)).unwrap_or_default();
        text.push_str(&format!("{}. [{kind}] {title}", i + 1));
        if !space.is_empty() {
            text.push_str(&format!(" — {space}"));
        }
        if !date.is_empty() {
            text.push_str(&format!(" · {date}"));
        }
        text.push('\n');
        if let Some(id) = content["id"].as_str() {
            text.push_str(&format!("   id: confluence:{id} · {link}\n"));
        }
        let excerpt = clip(&squash(&unescape_html(&unhighlight(r["excerpt"].as_str().unwrap_or_default()))), EXCERPT_CHARS);
        if !excerpt.is_empty() {
            text.push_str(&format!("   {excerpt}\n"));
        }
    }
    Ok(text)
}

async fn jira(settings: &config::SourceSettings, jql: &str, limit: u64) -> Result<String, String> {
    let fields = "summary,status,issuetype,project,updated,description";
    let url = format!("{}/rest/api/2/search?jql={}&maxResults={limit}&fields={fields}", settings.url, encode(jql));
    let body = get_json(Service::Jira, settings, &url).await?;
    let issues = body["issues"].as_array().map(Vec::as_slice).unwrap_or_default();
    let total = body["total"].as_u64().unwrap_or(issues.len() as u64);
    let mut text = format!("## Jira — {total} issue(s){}\n", showing(total, issues.len()));
    for (i, issue) in issues.iter().enumerate() {
        let key = issue["key"].as_str().unwrap_or_default();
        let f = &issue["fields"];
        let parts: Vec<&str> = [&f["status"]["name"], &f["issuetype"]["name"], &f["project"]["name"]]
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        let updated = f["updated"].as_str().map(|d| d.chars().take(10).collect::<String>()).unwrap_or_default();
        text.push_str(&format!("{}. {key} {} — {} · updated {updated}\n", i + 1, f["summary"].as_str().unwrap_or_default(), parts.join(" · ")));
        text.push_str(&format!("   id: jira:{key} · {}/browse/{key}\n", settings.url));
        let description = clip(&squash(f["description"].as_str().unwrap_or_default()), EXCERPT_CHARS / 2);
        if !description.is_empty() {
            text.push_str(&format!("   {description}\n"));
        }
    }
    Ok(text)
}

async fn bitbucket(settings: &config::SourceSettings, query: &str, limit: u64) -> Result<String, String> {
    let url = format!("{}/rest/search/latest/search", settings.url);
    let query = json!({
        "query": query,
        "entities": {"code": {"start": 0, "limit": limit}},
        "limits": {"primary": limit, "secondary": limit},
    });
    let response = request(Service::Bitbucket, reqwest::Method::POST, &url, Auth::Token(&settings.token))
        .json(&query)
        .send_through_proxy()
        .await
        .map_err(|e| failed(Service::Bitbucket, e).to_string())?;
    if response.headers().get("x-ausername").is_none() && response.status().is_success() {
        return Err(rejected());
    }
    let body = answer(Service::Bitbucket, response).await?;
    let code = &body["code"];
    let values = code["values"].as_array().map(Vec::as_slice).unwrap_or_default();
    let total = code["count"].as_u64().unwrap_or(values.len() as u64);
    let mut text = format!("## Bitbucket (code on default branches) — {total} file(s){}\n", showing(total, values.len()));
    for (i, v) in values.iter().enumerate() {
        let repo = &v["repository"];
        let (project, slug) = (repo["project"]["key"].as_str().unwrap_or_default(), repo["slug"].as_str().unwrap_or_default());
        let file = v["file"].as_str().unwrap_or_default();
        text.push_str(&format!("{}. {project}/{slug}: {file}\n", i + 1));
        text.push_str(&format!(
            "   id: bitbucket:{project}/{slug}/{file} · {}/projects/{project}/repos/{slug}/browse/{file}\n",
            settings.url
        ));
        let lines = v["hitContexts"].as_array().into_iter().flatten().flat_map(|c| c.as_array().into_iter().flatten());
        for line in lines.take(6) {
            let number = line["line"].as_u64().unwrap_or_default();
            let code = clip(&unescape_html(&strip_tags(line["text"].as_str().unwrap_or_default())), 200);
            text.push_str(&format!("   {number}: {}\n", code.trim_end()));
        }
    }
    Ok(text)
}

/// Confluence marks matches with @@@hl@@@ … @@@endhl@@@.
fn unhighlight(text: &str) -> String {
    text.replace("@@@hl@@@", "").replace("@@@endhl@@@", "")
}

fn strip_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for c in text.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// HTML character references: numeric ones and the named ones excerpts use (`&hellip;` …).
pub(in crate::knowledge) fn unescape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(';').filter(|&e| e <= 10);
        let decoded = end.and_then(|end| {
            let name = &rest[1..end];
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                "hellip" => Some('…'),
                "mdash" => Some('—'),
                "ndash" => Some('–'),
                "lsquo" => Some('‘'),
                "rsquo" => Some('’'),
                "ldquo" => Some('“'),
                "rdquo" => Some('”'),
                _ => {
                    let number = name.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok(),
                        None => number.parse().ok(),
                    };
                    code.and_then(char::from_u32)
                }
            };
            c.map(|c| (c, end))
        });
        match decoded {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}
