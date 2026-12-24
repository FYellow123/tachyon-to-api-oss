use super::*;
use super::services::unescape_html;
use crate::knowledge::test_support::service;
use crate::knowledge::Talk;
use serde_json::json;
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn args(query: &str) -> SearchArgs {
    SearchArgs { query: query.into(), ..SearchArgs::default() }
}

#[test]
fn cql_or_jql_alone_searches_only_its_system() {
    let only = |a: SearchArgs| plan(&a).unwrap().into_iter().map(|(s, _)| s).collect::<Vec<_>>();
    assert_eq!(only(args("決済")), Source::ALL.to_vec());
    assert_eq!(only(SearchArgs { cql: Some("space = DEV".into()), ..args("") }), [Service::Confluence.into()]);
    assert_eq!(only(SearchArgs { jql: Some("project = A".into()), ..args("x") }), [Service::Jira.into()]);
    let chosen = SearchArgs { sources: Some(vec!["jira".into(), "Bitbucket".into(), "jira".into(), "smb".into()]), ..args("x") };
    assert_eq!(only(chosen), [Service::Jira.into(), Service::Bitbucket.into(), Source::Smb]);
    assert!(plan(&args(" ")).is_err());
    assert!(plan(&SearchArgs { sources: Some(vec!["slack".into()]), ..args("x") }).is_err());
}

#[test]
fn character_references_are_decoded() {
    assert_eq!(unescape_html("a &hellip; b&nbsp;&lt;x&gt; &#x27;q&#39; &amp;amp; &#26085; & AT&T &unknown;"), "a … b <x> 'q' &amp; 日 & AT&T &unknown;");
}

#[test]
fn queries_are_escaped_for_each_engine() {
    assert_eq!(confluence_cql("a \"b\""), "siteSearch ~ \"a \\\"b\\\"\" and type in (page, blogpost, comment, attachment)");
    assert_eq!(jira_jql("決済 (QR) -エラー"), "text ~ \"決済 QR エラー\" ORDER BY updated DESC");
}

#[tokio::test]
async fn all_three_are_searched_and_listed_with_ids() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/wiki/rest/api/search"))
        .and(header("authorization", "Bearer c"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "totalSize": 42,
            "results": [{
                "content": {"id": "123", "type": "page"},
                "title": "@@@hl@@@決済@@@endhl@@@設計",
                "excerpt": "QR @@@hl@@@決済@@@endhl@@@ の\n 仕様",
                "url": "/pages/viewpage.action?pageId=123",
                "resultGlobalContainer": {"title": "開発"},
                "lastModified": "2026-11-05T13:44:46.046+09:00"
            }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/jira/rest/api/2/search"))
        .and(query_param("jql", "text ~ \"決済\" ORDER BY updated DESC"))
        .respond_with(ResponseTemplate::new(200).insert_header("X-AUSERNAME", "alice").set_body_json(json!({
            "total": 1,
            "issues": [{"key": "PAY-7", "fields": {"summary": "決済エラー", "status": {"name": "Open"}, "issuetype": {"name": "Bug"},
                "project": {"name": "Pay"}, "updated": "2026-11-01T10:00:00.000+0900", "description": "再現手順"}}]
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/bitbucket/rest/search/latest/search"))
        .and(body_partial_json(json!({"query": "決済", "entities": {"code": {"limit": 10}}})))
        .respond_with(ResponseTemplate::new(200).insert_header("X-AUSERNAME", "alice").set_body_json(json!({
            "code": {"count": 1, "values": [{
                "repository": {"slug": "pos", "project": {"key": "TP"}},
                "file": "src/pay.rs",
                "hitContexts": [[{"line": 12, "text": "// <em>決済</em> &lt;QR&gt;"}]]
            }]}
        })))
        .mount(&server)
        .await;
    let base = server.uri();
    let cfg = config::Knowledge {
        mcp: true,
        clients: config::McpClients::default(),
        confluence: service(&format!("{base}/wiki"), "c"),
        jira: service(&format!("{base}/jira"), "j"),
        bitbucket: service(&format!("{base}/bitbucket"), "b"),
        backlog: service(&format!("{base}/backlog"), ""),
        sharepoint: config::SharePoint::default(),
        smb: config::Smb::default(),
        teams: config::Teams::default(),
    };
    let files = FileServer::with_shares(None, "fileserver", Vec::new()); // not in the company network
    let text = search(&cfg, &files, &SharePoint::default(), &Teams::at(None), &args("決済"), &|_, _| {}).await.unwrap();
    assert!(text.contains("## File server \\\\fileserver\nThe search failed: the file server cannot be reached now"), "{text}");
    assert!(text.contains("## Confluence — 42 result(s), showing 1"), "{text}");
    assert!(text.contains("1. [page] 決済設計 — 開発 · 2026-11-05"), "{text}");
    assert!(text.contains(&format!("id: confluence:123 · {base}/wiki/pages/viewpage.action?pageId=123")), "{text}");
    assert!(text.contains("QR 決済 の 仕様"), "{text}");
    assert!(text.contains("1. PAY-7 決済エラー — Open · Bug · Pay · updated 2026-11-01"), "{text}");
    assert!(text.contains("id: jira:PAY-7"), "{text}");
    assert!(text.contains("1. TP/pos: src/pay.rs\n   id: bitbucket:TP/pos/src/pay.rs"), "{text}");
    assert!(text.contains("   12: // 決済 <QR>"), "{text}");
}

#[tokio::test]
async fn problems_are_reported_per_system() {
    let server = MockServer::start().await;
    // Jira takes a revoked token as anonymous.
    Mock::given(method("GET"))
        .and(path("/jira/rest/api/2/search"))
        .respond_with(ResponseTemplate::new(200).insert_header("X-AUSERNAME", "anonymous").set_body_json(json!({"total": 0, "issues": []})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/wiki/rest/api/search"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"statusCode": 400, "message": "Could not parse cql"})))
        .mount(&server)
        .await;
    let base = server.uri();
    let cfg = config::Knowledge {
        mcp: true,
        clients: config::McpClients::default(),
        confluence: service(&format!("{base}/wiki"), "c"),
        jira: service(&format!("{base}/jira"), "j"),
        bitbucket: service(&format!("{base}/bitbucket"), ""),
        backlog: service(&format!("{base}/backlog"), ""),
        sharepoint: config::SharePoint::default(),
        smb: config::Smb { enabled: false, ..config::Smb::default() },
        teams: config::Teams::default(),
    };
    let files = FileServer::new(None);
    let heard = std::sync::Mutex::new(Vec::new());
    let text = search(&cfg, &files, &SharePoint::default(), &Teams::at(None), &args("x"), &|service, talk| heard.lock().unwrap().push((service, talk))).await.unwrap();
    assert!(text.contains("## Confluence\nThe search failed: Confluence answered 400: Could not parse cql"), "{text}");
    assert!(text.contains("## Jira\nThe search failed: the token was not accepted"), "{text}");
    assert!(text.contains("## Bitbucket\nNot connected"), "{text}");
    // The file server is switched off: passed over, and said so only when it is asked for.
    assert!(!text.contains("File server"), "{text}");
    let asked = SearchArgs { sources: Some(vec!["smb".into()]), ..args("x") };
    let off = search(&cfg, &files, &SharePoint::default(), &Teams::at(None), &asked, &|_, _| panic!("a source that is off is not talked to")).await.unwrap();
    assert!(off.starts_with("## File server \\\\fileserver\nSwitched off"), "{off}");
    // So is Teams, which is off until the user switches it on.
    assert!(!text.contains("Teams"), "{text}");
    let asked = SearchArgs { sources: Some(vec!["teams".into()]), ..args("x") };
    let off = search(&cfg, &files, &SharePoint::default(), &Teams::at(None), &asked, &|_, _| panic!("a source that is off is not talked to")).await.unwrap();
    assert!(off.starts_with("## Teams messages\nSwitched off"), "{off}");
    // Only the connected systems were talked to, each from start to end; both failed.
    let mut heard = heard.into_inner().unwrap();
    heard.sort_by_key(|(service, talk)| (service.id(), *talk));
    let (confluence, jira): (Source, Source) = (Service::Confluence.into(), Service::Jira.into());
    assert_eq!(heard, [(confluence, Talk::Start), (confluence, Talk::Failed), (jira, Talk::Start), (jira, Talk::Failed)]);
}
