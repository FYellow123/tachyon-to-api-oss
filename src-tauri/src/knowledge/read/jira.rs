//! A Jira issue in full: its fields (also the non-empty custom ones, by their names), description,
//! comments, attachments, what Bitbucket links to it (Jira's development panel: commits, branches,
//! pull requests, as ids `read` takes) and its change history.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use super::size_text;
use crate::config;
use crate::knowledge::extract::html_to_markdown;
use crate::knowledge::search::{clip, get_json};
use crate::knowledge::{encode, Service};

/// Custom field kinds that mean nothing to a reader: the board's ordering, and the development
/// panel's summary (read in full below instead).
const SKIPPED_CUSTOM: &[&str] = &["gh-lexo-rank", "devsummary"];
const MESSAGE_CHARS: usize = 200;

pub(super) async fn issue(settings: &config::SourceSettings, key: &str) -> Result<String, String> {
    let url = format!("{}/rest/api/2/issue/{}?expand=renderedFields,names,schema,changelog", settings.url, encode(key));
    let issue = get_json(Service::Jira, settings, &url).await?;
    let (f, rendered) = (&issue["fields"], &issue["renderedFields"]);
    let list = |v: &Value| v.as_array().into_iter().flatten().map(value_text).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");

    let mut text = format!("# {key}: {}\n", f["summary"].as_str().unwrap_or_default());
    let facts = [
        ("Project", value_text(&f["project"])),
        ("Type", value_text(&f["issuetype"])),
        ("Status", value_text(&f["status"])),
        ("Resolution", value_text(&f["resolution"])),
        ("Priority", value_text(&f["priority"])),
        ("Assignee", value_text(&f["assignee"])),
        ("Reporter", value_text(&f["reporter"])),
        ("Created", day(&f["created"])),
        ("Updated", day(&f["updated"])),
        ("Resolved", day(&f["resolutiondate"])),
        ("Due", day(&f["duedate"])),
        ("Labels", list(&f["labels"])),
        ("Components", list(&f["components"])),
        ("Affects versions", list(&f["versions"])),
        ("Fix versions", list(&f["fixVersions"])),
    ];
    for (label, value) in facts.iter().filter(|(_, v)| !v.is_empty()) {
        text.push_str(&format!("{label}: {value}\n"));
    }
    let summary_of = |i: &Value| format!("{} {}", i["key"].as_str().unwrap_or_default(), i["fields"]["summary"].as_str().unwrap_or_default());
    if f["parent"].is_object() {
        text.push_str(&format!("Parent: {}\n", summary_of(&f["parent"])));
    }
    for link in f["issuelinks"].as_array().into_iter().flatten() {
        let (relation, other) = match (&link["outwardIssue"], &link["inwardIssue"]) {
            (out, _) if out.is_object() => (link["type"]["outward"].as_str(), out),
            (_, inward) => (link["type"]["inward"].as_str(), inward),
        };
        text.push_str(&format!("Link: {} {}\n", relation.unwrap_or("relates to"), summary_of(other)));
    }
    for sub in f["subtasks"].as_array().into_iter().flatten() {
        text.push_str(&format!("Subtask: {}\n", summary_of(sub)));
    }
    // Custom fields: short ones as lines here, long ones as sections after the description.
    let mut long_fields = Vec::new();
    for (name, value) in custom_fields(f, rendered, &issue["names"], &issue["schema"]) {
        if value.contains('\n') {
            long_fields.push((name, value));
        } else {
            text.push_str(&format!("{name}: {value}\n"));
        }
    }
    text.push_str(&format!("Link: {}/browse/{key}\n", settings.url));

    let description = match rendered["description"].as_str() {
        Some(html) if !html.trim().is_empty() => html_to_markdown(html),
        _ => f["description"].as_str().unwrap_or_default().to_string(),
    };
    if !description.trim().is_empty() {
        text.push_str(&format!("\n## Description\n{}\n", description.trim_end()));
    }
    for (name, value) in long_fields {
        text.push_str(&format!("\n## {name}\n{}\n", value.trim_end()));
    }
    let raw_comments = f["comment"]["comments"].as_array().map(Vec::as_slice).unwrap_or_default();
    let rendered_comments = rendered["comment"]["comments"].as_array().map(Vec::as_slice).unwrap_or_default();
    if !raw_comments.is_empty() {
        text.push_str(&format!("\n## Comments ({})\n", raw_comments.len()));
        for (i, c) in raw_comments.iter().enumerate() {
            let body = rendered_comments
                .get(i)
                .and_then(|r| r["body"].as_str())
                .map(html_to_markdown)
                .unwrap_or_else(|| c["body"].as_str().unwrap_or_default().to_string());
            text.push_str(&format!("\n### {} {}\n{}\n", value_text(&c["author"]), day(&c["created"]), body.trim_end()));
        }
    }
    let attachments = f["attachment"].as_array().map(Vec::as_slice).unwrap_or_default();
    if !attachments.is_empty() {
        text.push_str("\n## Attachments\n");
        for a in attachments {
            let size = a["size"].as_u64().map(size_text).unwrap_or_default();
            text.push_str(&format!(
                "- {} ({}{size}) — id jira-attachment:{}\n",
                a["filename"].as_str().unwrap_or_default(),
                a["mimeType"].as_str().unwrap_or("file"),
                a["id"].as_str().unwrap_or_default()
            ));
        }
    }
    if let Some(id) = issue["id"].as_str() {
        text.push_str(&development(settings, id).await);
    }
    text.push_str(&history(&issue["changelog"]));
    Ok(text)
}

/// A person's display name ("Alice Example", not the login), an option's value, a thing's name.
fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => sprint_name(s).unwrap_or_else(|| s.clone()),
        // Whole numbers come as 100.0 from Jira; big ids must not go through f64.
        Value::Number(n) if n.is_f64() => n.as_f64().filter(|f| f.fract() == 0.0 && f.abs() < 1e15).map(|f| format!("{f:.0}")).unwrap_or_else(|| n.to_string()),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => if *b { "yes" } else { "no" }.into(),
        Value::Array(items) => items.iter().map(value_text).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "),
        Value::Object(o) => {
            let own = ["displayName", "value", "name", "title", "key"].iter().find_map(|k| o.get(*k).and_then(Value::as_str)).unwrap_or_default();
            // A cascading select: "parent / child".
            match o.get("child").map(value_text).filter(|c| !c.is_empty()) {
                Some(child) => format!("{own} / {child}"),
                None => own.to_string(),
            }
        }
        Value::Null => String::new(),
    }
}

/// Jira Server writes sprints as "com.atlassian.greenhopper.service.sprint.Sprint@1a[id=1,…,name=Sprint 3,…]".
fn sprint_name(text: &str) -> Option<String> {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.Sprint@[0-9a-f]+\[.*?\bname=([^,\]]*)").expect("sprint pattern"));
    NAME.captures(text).map(|c| c[1].to_string())
}

/// The non-empty custom fields as (name, text), in the order Jira lists them.
fn custom_fields(fields: &Value, rendered: &Value, names: &Value, schema: &Value) -> Vec<(String, String)> {
    let empty = Map::new();
    let fields = fields.as_object().unwrap_or(&empty);
    fields
        .iter()
        .filter(|(id, _)| id.starts_with("customfield_"))
        .filter(|(id, _)| {
            let kind = schema[id.as_str()]["custom"].as_str().unwrap_or_default();
            !SKIPPED_CUSTOM.iter().any(|skip| kind.contains(skip))
        })
        .filter_map(|(id, value)| {
            let text = match (value, rendered[id.as_str()].as_str()) {
                // Text areas: their rendered HTML keeps the lists and tables.
                (Value::String(_), Some(html)) if html.contains('<') => html_to_markdown(html).trim().to_string(),
                _ => value_text(value).trim().to_string(),
            };
            let name = names[id.as_str()].as_str().unwrap_or(id).to_string();
            (!text.is_empty()).then_some((name, text))
        })
        .collect()
}

/// Jira's development panel: the commits, branches and pull requests Bitbucket ties to the issue
/// (by its key in their messages and names). Empty when there are none or it cannot be asked.
async fn development(settings: &config::SourceSettings, issue_id: &str) -> String {
    let ask = |kind: &str| {
        let url = format!("{}/rest/dev-status/1.0/issue/detail?issueId={}&applicationType=stash&dataType={kind}", settings.url, encode(issue_id));
        async move { get_json(Service::Jira, settings, &url).await }
    };
    let (repositories, pull_requests) = tokio::join!(ask("repository"), ask("pullrequest"));
    let details = |answer: &Result<Value, String>| -> Vec<Value> {
        match answer {
            Ok(v) => v["detail"].as_array().cloned().unwrap_or_default(),
            Err(e) => {
                log::debug!("Jira development panel: {e}");
                Vec::new()
            }
        }
    };
    let mut commits = String::new();
    for detail in details(&repositories) {
        for repo in detail["repositories"].as_array().into_iter().flatten() {
            let Some(name) = repo["url"].as_str().and_then(repo_of_link) else { continue };
            for c in repo["commits"].as_array().into_iter().flatten() {
                let message = c["message"].as_str().unwrap_or_default().lines().next().unwrap_or_default();
                commits.push_str(&format!(
                    "- {} {} · bitbucket-commit:{name}/{}\n  {}\n",
                    day_time(&c["authorTimestamp"]),
                    value_text(&c["author"]),
                    c["id"].as_str().unwrap_or_default(),
                    clip(message, MESSAGE_CHARS)
                ));
            }
        }
    }
    let (mut prs, mut branches) = (String::new(), String::new());
    for detail in details(&pull_requests) {
        for pr in detail["pullRequests"].as_array().into_iter().flatten() {
            let number = pr["id"].as_str().unwrap_or_default().trim_start_matches('#');
            let id = pr["url"].as_str().and_then(repo_of_link).map(|name| format!(" · bitbucket-pr:{name}/{number}")).unwrap_or_default();
            prs.push_str(&format!(
                "- #{number} {} — {} · {} → {}{id}\n",
                pr["name"].as_str().unwrap_or_default(),
                pr["status"].as_str().unwrap_or_default(),
                pr["source"]["branch"].as_str().unwrap_or_default(),
                pr["destination"]["branch"].as_str().unwrap_or_default()
            ));
        }
        for branch in detail["branches"].as_array().into_iter().flatten() {
            let name = branch["name"].as_str().unwrap_or_default();
            let repo = branch["repository"]["url"].as_str().or(branch["url"].as_str()).and_then(repo_of_link);
            match repo {
                Some(repo) => branches.push_str(&format!("- {name} — bitbucket-commits:{repo}?at={name}\n")),
                None => branches.push_str(&format!("- {name}\n")),
            }
        }
    }
    if commits.is_empty() && prs.is_empty() && branches.is_empty() {
        return String::new();
    }
    let mut text = String::from("\n## Development (Bitbucket)\n");
    for (title, part) in [("Commits", commits), ("Pull requests", prs), ("Branches", branches)] {
        if !part.is_empty() {
            text.push_str(&format!("{title}:\n{part}"));
        }
    }
    text
}

/// "PROJECT/repo" of a Bitbucket link (…/projects/P/repos/r/…, or …/users/u/repos/r/… as "~U/r").
pub(super) fn repo_of_link(link: &str) -> Option<String> {
    static REPO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/(projects|users)/([^/?#]+)/repos/([^/?#]+)").expect("repo pattern"));
    let c = REPO.captures(link)?;
    let decode = |s: &str| percent_encoding::percent_decode_str(s).decode_utf8_lossy().to_string();
    let project = decode(&c[2]);
    let project = if &c[1] == "users" { format!("~{}", project.to_uppercase()) } else { project };
    Some(format!("{project}/{}", decode(&c[3])))
}

/// The change log, oldest first: who changed which field when, from what to what.
fn history(changelog: &Value) -> String {
    let entries: Vec<String> = changelog["histories"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|h| {
            let changes: Vec<String> = h["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| {
                    let from = item["fromString"].as_str().unwrap_or_default();
                    let to = item["toString"].as_str().unwrap_or_default();
                    let field = item["field"].as_str().unwrap_or_default();
                    // On one line: a changed description would otherwise break up the list.
                    let line = |s: &str| clip(&s.split_whitespace().collect::<Vec<_>>().join(" "), 80);
                    (!from.is_empty() || !to.is_empty()).then(|| format!("{field}: {} → {}", line(from), line(to)))
                })
                .collect();
            (!changes.is_empty()).then(|| format!("- {} {}: {}\n", day_time(&h["created"]), value_text(&h["author"]), changes.join("; ")))
        })
        .collect();
    if entries.is_empty() {
        return String::new();
    }
    format!("\n## History ({})\n{}", entries.len(), entries.concat())
}

fn day(v: &Value) -> String {
    v.as_str().map(|d| d.chars().take(10).collect()).unwrap_or_default()
}

/// "2026-11-05T10:00:00.000+0900" (or milliseconds) as "2026-11-05 10:00".
fn day_time(v: &Value) -> String {
    if let Some(ms) = v.as_i64() {
        return chrono::DateTime::from_timestamp_millis(ms)
            .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_default();
    }
    v.as_str().map(|s| s.chars().take(16).collect::<String>().replace('T', " ")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn people_options_and_sprints_read_as_their_names() {
        assert_eq!(value_text(&json!({"name": "alice@example.com", "displayName": "Alice Example"})), "Alice Example");
        assert_eq!(value_text(&json!({"value": "東日本", "child": {"value": "東京"}})), "東日本 / 東京");
        assert_eq!(value_text(&json!(100.0)), "100");
        assert_eq!(value_text(&json!(1.5)), "1.5");
        assert_eq!(value_text(&json!(9_007_199_254_740_993_u64)), "9007199254740993");
        assert_eq!(value_text(&json!(["com.atlassian.greenhopper.service.sprint.Sprint@1f[id=3,rapidViewId=1,state=ACTIVE,name=Sprint 3,startDate=x]"])), "Sprint 3");
        assert_eq!(repo_of_link("https://h/bitbucket/projects/MIDDLEWARE/repos/sample-repo/commits/abc").as_deref(), Some("MIDDLEWARE/sample-repo"));
        assert_eq!(repo_of_link("https://h/bitbucket/users/a.b_c/repos/x/browse").as_deref(), Some("~A.B_C/x"));
    }

    #[test]
    fn custom_fields_are_named_and_the_noise_left_out() {
        let fields = json!({"customfield_1": "PROJ20-75", "customfield_2": "0|i0b7e4:", "customfield_3": null, "customfield_4": "a\nb", "summary": "x",
            "customfield_5": {"displayName": "Carol Example"}});
        let names = json!({"customfield_1": "エピック リンク", "customfield_2": "ランク", "customfield_4": "メモ", "customfield_5": "承認者"});
        let schema = json!({"customfield_2": {"custom": "com.pyxis.greenhopper.jira:gh-lexo-rank"}});
        let rendered = json!({"customfield_4": "<p>a<br/>b</p>"});
        let got = custom_fields(&fields, &rendered, &names, &schema);
        assert_eq!(got, vec![("エピック リンク".into(), "PROJ20-75".into()), ("メモ".into(), "a\nb".into()), ("承認者".into(), "Carol Example".into())]);
    }

    #[test]
    fn the_history_lists_the_changes() {
        let log = json!({"histories": [
            {"created": "2026-11-05T10:00:00.000+0900", "author": {"displayName": "Bob Example"}, "items": [
                {"field": "status", "fromString": "ToDo", "toString": "進行中"}, {"field": "x", "fromString": null, "toString": null}]}
        ]});
        assert_eq!(history(&log), "\n## History (1)\n- 2026-11-05 10:00 Bob Example: status: ToDo → 進行中\n");
    }
}
