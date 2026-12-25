//! The MCP `search` tool: Confluence, Jira, Bitbucket, Backlog, SharePoint, the file server and Teams at
//! once, as one text for the model.
//!
//! Each system is searched with its own engine: Confluence's CQL `siteSearch` (pages, blog posts,
//! comments, and the text inside attachments), Jira's `text ~` (summary, description, comments),
//! Bitbucket's code search (default branches), Backlog's keyword searches (backlog.rs),
//! SharePoint's search (sharepoint.rs: what is written in the files and pages of its sites and of
//! OneDrive), the app's own index of the file server's folder and file names (smb.rs), and the
//! messages the Teams app keeps on this computer (teams.rs). A system that is not
//! connected or fails gets a line saying so; the others still answer.

mod services;

use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use super::{failed, request, Auth, FileServer, Report, Service, SharePoint, Source, Talking, Teams};
use app_shared::knowledge as config;
use crate::net::ThroughProxy;
use services::search_one;
pub(super) use services::unescape_html;

const DEFAULT_LIMIT: u64 = 10;
const MAX_LIMIT: u64 = 25;
/// Each system's search is given up after this.
const SEARCH_TIMEOUT: Duration = Duration::from_secs(45);
pub(super) const EXCERPT_CHARS: usize = 300;

/// The tool's arguments (see server/mcp.rs for their descriptions).
#[derive(Debug, Default, Clone, Deserialize)]
pub struct SearchArgs {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub sources: Option<Vec<String>>,
    #[serde(default)]
    pub cql: Option<String>,
    #[serde(default)]
    pub jql: Option<String>,
    #[serde(default)]
    pub limit: Option<u64>,
}

/// What to search where: Err for arguments that cannot be searched at all.
fn plan(args: &SearchArgs) -> Result<Vec<(Source, Option<String>)>, String> {
    let query = args.query.trim();
    let cql = args.cql.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let jql = args.jql.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if query.is_empty() && cql.is_none() && jql.is_none() {
        return Err("give a query (or cql for Confluence, jql for Jira)".into());
    }
    let sources: Vec<Source> = match args.sources.as_deref() {
        Some(list) if !list.is_empty() => list
            .iter()
            .map(|s| Source::from_id(s).ok_or_else(|| format!("unknown source {s:?}: use confluence, jira, bitbucket, backlog, sharepoint, smb or teams")))
            .collect::<Result<_, _>>()?,
        // A CQL or JQL query alone searches only its own system.
        _ if cql.is_some() || jql.is_some() => {
            [cql.map(|_| Service::Confluence.into()), jql.map(|_| Service::Jira.into())].into_iter().flatten().collect()
        }
        _ => Source::ALL.to_vec(),
    };
    let mut seen = Vec::new();
    Ok(sources
        .into_iter()
        .filter(|s| {
            let new = !seen.contains(s);
            seen.push(*s);
            new
        })
        .map(|s| {
            let query = match s {
                Source::Service(Service::Confluence) => cql.map(str::to_string).or_else(|| (!query.is_empty()).then(|| confluence_cql(query))),
                Source::Service(Service::Jira) => jql.map(str::to_string).or_else(|| (!query.is_empty()).then(|| jira_jql(query))),
                _ => (!query.is_empty()).then(|| query.to_string()),
            };
            (s, query)
        })
        .collect())
}

/// Search; per-system problems are reported in the text, Err only for unusable arguments.
/// `report` hears of each system searched (the connected ones the arguments ask for).
pub async fn search(
    cfg: &config::Knowledge,
    files: &FileServer,
    sharepoint: &SharePoint,
    teams: &Teams,
    args: &SearchArgs,
    report: Report<'_>,
) -> Result<String, String> {
    let plan = plan(args)?;
    let limit = args.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    // The file server or Teams, switched off, is passed over, unless it is asked for by name.
    let named = args.sources.as_deref().is_some_and(|list| !list.is_empty());
    let searches = plan.into_iter().map(|(source, query)| {
        async move {
            let Some(query) = query else {
                return format!("## {}\nNot searched: it needs a query.\n", source.label());
            };
            let service = match source {
                Source::Service(service) => service,
                Source::Smb => return file_server(&cfg.smb, files, &query, limit, named, report).await,
                Source::Teams => return teams_messages(&cfg.teams, teams, &query, limit, named, report).await,
                Source::SharePoint if !cfg.sharepoint.connected => return not_connected(source.label()),
                Source::SharePoint => {
                    let search = sharepoint.search(&cfg.sharepoint, &query, limit);
                    return section("## SharePoint", source, source.label(), report, search).await;
                }
            };
            let settings = service.settings(cfg).clone();
            if settings.token.is_empty() {
                return not_connected(service.label());
            }
            let head = format!("## {}", service.label());
            section(&head, service, service.label(), report, search_one(service, &settings, &query, limit)).await
        }
    });
    let sections: Vec<String> = futures_util::future::join_all(searches).await.into_iter().filter(|section| !section.is_empty()).collect();
    let mut text = sections.join("\n");
    text.push_str("\nRead any result in full with the `read` tool and its id.\n");
    Ok(text)
}

fn not_connected(label: &str) -> String {
    format!("## {label}\nNot connected: the user can connect it {}.\n", crate::connections_page())
}

/// The file server's section: folders and files by name, from the app's index of them.
async fn file_server(cfg: &config::Smb, files: &FileServer, query: &str, limit: u64, named: bool, report: Report<'_>) -> String {
    let head = format!("## {} \\\\{}", Source::Smb.label(), cfg.server);
    if !cfg.enabled {
        let off = format!("Switched off: the user can switch it on in the diagram {} (a click on its box).", crate::connections_page());
        return if named { format!("{head}\n{off}\n") } else { String::new() };
    }
    section(&head, Source::Smb, "the file server", report, files.search(query, limit as usize)).await
}

/// The section of the messages the Teams app keeps on this computer.
async fn teams_messages(cfg: &config::Teams, teams: &Teams, query: &str, limit: u64, named: bool, report: Report<'_>) -> String {
    if !cfg.enabled {
        let off = format!("Switched off: the user can switch it on in the diagram {} (a click on its box).", crate::connections_page());
        return if named { format!("## Teams messages\n{off}\n") } else { String::new() };
    }
    section("## Teams messages", Source::Teams, "Teams", report, teams.search(cfg, query, limit as usize)).await
}

/// One system's section of the results: what its search found, in the time it may take, or
/// under `head` why there is nothing (`name`: the system, for the log).
async fn section(
    head: &str,
    source: impl Into<Source>,
    name: &str,
    report: Report<'_>,
    search: impl Future<Output = Result<String, String>>,
) -> String {
    let mut talking = Talking::start(source, report);
    match tokio::time::timeout(SEARCH_TIMEOUT, search).await {
        Ok(Ok(text)) => {
            talking.done();
            text
        }
        Ok(Err(e)) => {
            log::warn!("MCP search: {name} failed ({e})");
            format!("{head}\nThe search failed: {e}\n")
        }
        Err(_) => format!("{head}\nThe search took too long and was given up.\n"),
    }
}

/// `siteSearch ~ "…"` over the kinds of content that have text.
fn confluence_cql(query: &str) -> String {
    format!("siteSearch ~ \"{}\" and type in (page, blogpost, comment, attachment)", quoted(query))
}

/// Jira's text search; Lucene's special characters would make it a syntax error.
fn jira_jql(query: &str) -> String {
    let plain: String = query.chars().map(|c| if "+-&|!(){}[]^~*?\\:\"/".contains(c) { ' ' } else { c }).collect();
    format!("text ~ \"{}\" ORDER BY updated DESC", plain.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn quoted(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn rejected() -> String {
    format!("the token was not accepted (revoked or expired?): reconnect {}", crate::connections_page())
}

/// GET `url` of a system with the user's token, as JSON. An answer for nobody (Jira's and
/// Confluence's way of refusing a token) and one for a thing that is not there are errors of
/// their own.
pub(super) async fn get_json(service: Service, settings: &config::SourceSettings, url: &str) -> Result<Value, String> {
    let response = request(service, reqwest::Method::GET, url, Auth::Token(&settings.token))
        .header("Accept", "application/json")
        .send_through_proxy()
        .await
        .map_err(|e| failed(service, e).to_string())?;
    let user = response.headers().get("x-ausername").and_then(|v| v.to_str().ok());
    if user.is_some_and(|user| user.eq_ignore_ascii_case("anonymous")) {
        return Err(rejected());
    }
    if response.status().as_u16() == 404 {
        return Err(format!("not found on {} (or the user may not see it)", service.label()));
    }
    answer(service, response).await
}

/// The JSON body, or the server's own error message.
pub(super) async fn answer(service: Service, response: reqwest::Response) -> Result<Value, String> {
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if status.as_u16() == 401 || (status.as_u16() == 403 && text.contains("Not permitted")) {
        return Err(rejected());
    }
    if !status.is_success() {
        let body: Value = serde_json::from_str(&text).unwrap_or_default();
        let messages: Vec<String> = [&body["message"], &body["errorMessages"], &body["errors"]]
            .iter()
            .flat_map(|v| match v {
                Value::String(s) => vec![s.clone()],
                Value::Array(items) => items.iter().filter_map(|i| i.as_str().or(i["message"].as_str()).map(str::to_string)).collect(),
                Value::Object(map) => map.values().filter_map(|i| i.as_str().map(str::to_string)).collect(),
                _ => Vec::new(),
            })
            .collect();
        let detail = if messages.is_empty() { clip(&squash(&text), 200) } else { messages.join("; ") };
        return Err(format!("{} answered {}: {detail}", service.label(), status.as_u16()));
    }
    serde_json::from_str(&text).map_err(|e| format!("{} sent something unexpected ({e})", service.label()))
}

pub(super) fn showing(total: u64, shown: usize) -> String {
    if total > shown as u64 { format!(", showing {shown}") } else { String::new() }
}

pub(super) fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests;
