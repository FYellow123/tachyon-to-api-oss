use super::*;
use super::read::file_name;
use super::search::excerpt;
use crate::knowledge::test_support::service;
use serde_json::json;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[test]
fn ids_and_links_are_understood() {
    assert_eq!(parse("backlog", "tp-12"), Some(Item::Issue("TP-12".into())));
    assert_eq!(parse("backlog-file", "77/901"), Some(Item::File { project: "77".into(), id: "901".into() }));
    assert_eq!(parse("backlog-attachment", "tp-12/5"), Some(Item::IssueAttachment { issue: "TP-12".into(), id: "5".into() }));
    assert_eq!(parse("backlog-file", "77"), None);
    assert_eq!(parse_link("/view/TP-12#comment-1"), Some(Item::Issue("TP-12".into())));
    assert_eq!(parse_link("/alias/wiki/123"), Some(Item::Wiki("123".into())));
    assert_eq!(parse_link("/document/TP/0195ab"), Some(Item::Document("0195ab".into())));
    assert_eq!(parse_link("/dashboard"), None);
}

#[test]
fn file_names_and_excerpts() {
    assert_eq!(file_name("attachment; filename=\"a.pdf\"; filename*=UTF-8''%E8%A8%AD%E8%A8%88.pdf").as_deref(), Some("設計.pdf"));
    assert_eq!(file_name("attachment; filename=\"a.pdf\"").as_deref(), Some("a.pdf"));
    assert_eq!(file_name("inline"), None);
    let text = format!("{}決済の仕様{}", "前".repeat(100), "後".repeat(300));
    let e = excerpt(&text, &["決済".to_string()]);
    assert!(e.starts_with("…前") && e.contains("決済の仕様") && e.ends_with('…'), "{e}");
    assert_eq!(excerpt("短い", &["x".to_string()]), "短い");
    let doc = "#### ・日時 {#JmX}\n- [**決済**：]{.textStyle color=\"\" backgroundColor=\"\"} [リンク](https://x)";
    assert_eq!(plain_document(doc), "#### ・日時\n- **決済**： [リンク](https://x)");
    let doc = "#### &#12288;&#12288;NIST\n[\\[UT-934\\] 結果](https://x/view/UT-934){.backlog} &#x41;&#99999999;";
    assert_eq!(plain_document(doc), "#### \u{3000}\u{3000}NIST\n[\\[UT-934\\] 結果](https://x/view/UT-934) A&#99999999;");
}

#[tokio::test]
async fn issues_are_filtered_by_project_status_and_assignee() {
    let server = MockServer::start().await;
    let reply = |body: Value| ResponseTemplate::new(200).set_body_json(body);
    Mock::given(method("GET")).and(path("/api/v2/projects"))
        .respond_with(reply(json!([
            {"id": 1, "projectKey": "TP", "useWiki": true, "useDocument": false, "useFileSharing": false},
            {"id": 2, "projectKey": "EX", "useWiki": true, "useDocument": false, "useFileSharing": false}
        ])))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/api/v2/projects/2/statuses"))
        .respond_with(reply(json!([{"id": 1, "name": "未対応"}, {"id": 2, "name": "処理中"}, {"id": 4, "name": "完了"}, {"id": 900, "name": "確認待ち"}])))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/api/v2/users/myself")).respond_with(reply(json!({"id": 77}))).mount(&server).await;
    Mock::given(method("GET")).and(path("/api/v2/issues"))
        .and(query_param("projectId[]", "2"))
        .and(query_param("statusId[]", "900"))
        .and(query_param("assigneeId[]", "77"))
        .and(query_param("keyword", "ABC100"))
        .respond_with(reply(json!([{"issueKey": "EX-1", "summary": "ABC100", "status": {"name": "確認待ち"}, "updated": "2026-11-01T00:00:00Z"}])))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/api/v2/issues/count")).respond_with(reply(json!({"count": 1}))).mount(&server).await;
    let settings = service(&server.uri(), "k");

    let text = search(&settings, "ABC100 project:ex status:確認待ち assignee:me", 10).await.unwrap();
    assert!(text.contains("### Issues — 1 (project EX, status 確認待ち, assignee me)\n1. EX-1 ABC100 — 確認待ち"), "{text}");
    assert!(text.contains("filter issues only") && !text.contains("### Wiki"), "{text}");
    let unknown = search(&settings, "project:NOPE", 10).await.unwrap_err();
    assert!(unknown.contains("no Backlog project NOPE among the user's: TP, EX"), "{unknown}");
    let status = search(&settings, "project:EX status:保留", 10).await.unwrap();
    assert!(status.contains("no Backlog status \"保留\": use status:open (not done) or one of 処理中, 完了, 未対応, 確認待ち"), "{status}");
}

#[tokio::test]
async fn search_reads_issues_wiki_documents_and_files() {
    let server = MockServer::start().await;
    let reply = |body: Value| ResponseTemplate::new(200).set_body_json(body);
    Mock::given(method("GET")).and(path("/api/v2/projects")).and(query_param("apiKey", "k"))
        .respond_with(reply(json!([
            {"id": 1, "projectKey": "TP", "useWiki": true, "useDocument": true, "useFileSharing": true},
            {"id": 2, "projectKey": "OLD", "useWiki": false, "useDocument": false, "useFileSharing": false}
        ])))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/api/v2/issues")).and(query_param("keyword", "決済 仕様"))
        .respond_with(reply(json!([{"issueKey": "TP-12", "summary": "決済エラー", "status": {"name": "処理中"},
            "issueType": {"name": "バグ"}, "assignee": {"name": "山田"}, "updated": "2026-11-01T10:00:00Z", "description": "再現手順"}])))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/api/v2/issues/count")).respond_with(reply(json!({"count": 37}))).mount(&server).await;
    Mock::given(method("GET")).and(path("/api/v2/wikis")).and(query_param("projectIdOrKey", "1"))
        .respond_with(reply(json!([{"id": 55, "projectId": 1, "name": "決済設計", "content": "QR 決済 の 仕様", "updated": "2026-10-01T00:00:00Z"}])))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/api/v2/documents"))
        .respond_with(reply(json!([{"id": "0195ab", "projectId": 1, "title": "運用手順", "plain": "決済 仕様 の 手順", "updated": "2026-09-01T00:00:00Z"}])))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/api/v2/projects/1/files/metadata/"))
        .respond_with(reply(json!([{"id": 8, "type": "directory", "name": "設計"}, {"id": 9, "type": "file", "name": "readme.txt", "size": 10}])))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/api/v2/projects/1/files/metadata/%E8%A8%AD%E8%A8%88"))
        .respond_with(reply(json!([{"id": 10, "type": "file", "name": "決済仕様.xlsx", "size": 4096}])))
        .mount(&server).await;
    let settings = service(&server.uri(), "k");

    let text = search(&settings, "決済 仕様", 10).await.unwrap();
    assert!(text.contains("### Issues — 37, showing 1\n1. TP-12 決済エラー — 処理中 · バグ · 山田 · updated 2026-11-01"), "{text}");
    assert!(text.contains(&format!("id: backlog:TP-12 · {}/view/TP-12", server.uri())), "{text}");
    assert!(text.contains("1. 決済設計 — TP · updated 2026-10-01\n   id: backlog-wiki:55"), "{text}");
    assert!(text.contains("1. 運用手順 — TP · updated 2026-09-01\n   id: backlog-doc:0195ab"), "{text}");
    assert!(text.contains("1. /設計/決済仕様.xlsx — TP, 4 KB\n   id: backlog-file:1/10"), "{text}");
    assert!(!text.contains("readme"), "{text}");
}

#[tokio::test]
async fn issues_are_read_with_comments_and_attachments() {
    let server = MockServer::start().await;
    let reply = |body: Value| ResponseTemplate::new(200).set_body_json(body);
    Mock::given(method("GET")).and(path("/api/v2/issues/TP-12"))
        .respond_with(reply(json!({"issueKey": "TP-12", "summary": "決済エラー", "projectId": 1, "status": {"name": "処理中"},
            "description": "再現手順", "attachments": [{"id": 5, "name": "log.txt", "size": 2048}],
            "sharedFiles": [{"id": 10, "dir": "/設計/", "name": "仕様.xlsx"}]})))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/api/v2/issues/TP-12/comments"))
        .respond_with(reply(json!([
            {"id": 1, "content": "確認します", "createdUser": {"name": "田中"}, "created": "2026-11-02T00:00:00Z"},
            {"id": 2, "content": null, "changeLog": [{"field": "status", "originalValue": "未対応", "newValue": "処理中"}],
             "createdUser": {"name": "山田"}, "created": "2026-11-03T00:00:00Z"}
        ])))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/api/v2/issues/TP-12/attachments/5"))
        .respond_with(ResponseTemplate::new(200)
            .insert_header("content-disposition", "attachment; filename*=UTF-8''log.txt")
            .set_body_string("ERROR timeout"))
        .mount(&server).await;
    let settings = service(&server.uri(), "k");

    let text = read(&settings, &Item::Issue("TP-12".into())).await.unwrap();
    assert!(text.starts_with("# TP-12: 決済エラー\nStatus: 処理中\n"), "{text}");
    assert!(text.contains("## Description\n再現手順"), "{text}");
    assert!(text.contains("### 田中 2026-11-02\n確認します"), "{text}");
    assert!(text.contains("### 山田 2026-11-03\n(changed status: 未対応 → 処理中)"), "{text}");
    assert!(text.contains("- log.txt (2 KB) — id backlog-attachment:TP-12/5"), "{text}");
    assert!(text.contains("- /設計/仕様.xlsx — id backlog-file:1/10"), "{text}");
    let log = read(&settings, &Item::IssueAttachment { issue: "TP-12".into(), id: "5".into() }).await.unwrap();
    assert_eq!(log, "# log.txt\n\nERROR timeout");
}
