use super::*;
use crate::knowledge::test_support::service;
use serde_json::json;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn cfg(base: &str) -> config::Knowledge {
    config::Knowledge {
        mcp: true,
        clients: config::McpClients::default(),
        confluence: service(&format!("{base}/wiki"), "c"),
        jira: service(&format!("{base}/jira"), "j"),
        bitbucket: service(&format!("{base}/bitbucket"), "b"),
        backlog: service(&format!("{base}/backlog"), "l"),
        sharepoint: config::SharePoint::default(),
        smb: config::Smb::default(),
        teams: config::Teams::default(),
    }
}

/// The text `read` gives for `id`, with nowhere to hand a file over to.
async fn read(
    cfg: &config::Knowledge,
    files: &FileServer,
    sharepoint: &SharePoint,
    id: &str,
    offset: usize,
    report: Report<'_>,
) -> Result<String, String> {
    let asked = Asked { id, offset, original: false };
    super::read(cfg, files, sharepoint, &Teams::at(None), &Originals::default(), asked, report).await.map(|reading| reading.text)
}

fn bb(path: &str, at: Option<&str>) -> Target {
    Target::Bitbucket { project: "TP".into(), repo: "pos".into(), what: bitbucket::What::Path { path: path.into(), at: at.map(Into::into) } }
}

fn bb_what(what: bitbucket::What) -> Target {
    Target::Bitbucket { project: "TP".into(), repo: "pos".into(), what }
}

#[test]
fn ids_and_links_are_understood() {
    let cfg = cfg("https://at.example.test");
    assert_eq!(parse("confluence:123", &cfg), Ok(Target::Confluence("123".into())));
    assert_eq!(parse(" jira:pay-7 ", &cfg), Ok(Target::Jira("PAY-7".into())));
    assert_eq!(parse("jira-attachment:10001", &cfg), Ok(Target::JiraAttachment("10001".into())));
    let file = bb("src/設計 書.md", None);
    assert_eq!(parse("bitbucket:TP/pos/src/設計 書.md", &cfg), Ok(file.clone()));
    assert_eq!(parse("https://at.example.test/bitbucket/projects/TP/repos/pos/browse/src/%E8%A8%AD%E8%A8%88%20%E6%9B%B8.md", &cfg), Ok(file));
    assert_eq!(parse("https://at.example.test/wiki/pages/viewpage.action?pageId=55", &cfg), Ok(Target::Confluence("55".into())));
    assert_eq!(parse("https://at.example.test/wiki/spaces/DEV/pages/77/Title", &cfg), Ok(Target::Confluence("77".into())));
    assert_eq!(parse("https://at.example.test/jira/browse/ABC-1", &cfg), Ok(Target::Jira("ABC-1".into())));
    assert_eq!(parse("https://at.example.test/backlog/view/TP-1", &cfg), Ok(Target::Backlog(backlog::Item::Issue("TP-1".into()))));
    assert_eq!(parse("backlog-wiki:55", &cfg), Ok(Target::Backlog(backlog::Item::Wiki("55".into()))));
    // The project alone: its repositories.
    let repos = Target::Bitbucket { project: "TP".into(), repo: String::new(), what: bitbucket::What::Repos };
    assert_eq!(parse("bitbucket:TP", &cfg), Ok(repos));
    // The file server's ids are not these systems' (smb::parse_id takes them first).
    assert!(parse("smb:d_share", &cfg).is_err());
    assert!(parse(r"\\elsewhere\share\a.txt", &cfg).is_err());
    assert!(parse("slack:1", &cfg).is_err());
    assert!(parse("https://elsewhere.test/x", &cfg).is_err());
}

#[test]
fn ids_that_lead_out_of_their_place_are_refused() {
    let cfg = cfg("https://at.example.test");
    // The address resolves ".." (written as %2e%2e too): the token would go to another endpoint.
    for id in [
        "bitbucket:TP/pos/../../../../../access-tokens/latest/users/me",
        "bitbucket:TP/pos/src/./a.md",
        "bitbucket:../pos/a.md",
        "bitbucket-commits:TP/pos/../x",
        "https://at.example.test/bitbucket/projects/TP/repos/pos/browse/a/%2e%2e/%2e%2e/b",
        "confluence:..",
        "jira:..",
        "jira-attachment:.",
        "backlog-wiki:..",
        "backlog-file:../5",
    ] {
        assert!(parse(id, &cfg).unwrap_err().contains("\"..\""), "{id}");
    }
    // Names that only have dots in them are files like any other.
    assert_eq!(parse("bitbucket:TP/pos/.github/a..b.md", &cfg), Ok(bb(".github/a..b.md", None)));
    let sharepoint = config::SharePoint::default();
    assert!(sharepoint::parse_id("sharepoint:/sites/a/../_api/web", &sharepoint).is_none());
    assert!(sharepoint::parse_id("sharepoint:/sites/a/Docs/v1..2.docx", &sharepoint).is_some());
}

#[test]
fn long_texts_come_in_pages_cut_at_lines() {
    let line = "あ".repeat(99) + "\n";
    let text = line.repeat(300); // 30,000 characters
    let first = page(&text, 0, "confluence:1");
    assert!(first.ends_with("[Characters 0–20000 of 30000. Continue with read(id: \"confluence:1\", offset: 20000).]"), "{}", &first[first.len() - 120..]);
    let second = page(&text, 20_000, "confluence:1");
    assert!(second.starts_with("[Continued from character 20000 of 30000.]"));
    assert!(!second.contains("Continue with"));
    assert_eq!(page(&text, 30_000, "x"), "[Nothing more: x has 30000 characters.]");
    assert_eq!(page("short", 0, "x"), "short");
}

#[tokio::test]
async fn pages_issues_and_files_are_read() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/wiki/rest/api/content/123"))
        .and(header("authorization", "Bearer c"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "123", "type": "page", "title": "決済設計",
            "space": {"name": "開発"}, "ancestors": [{"title": "TOP"}],
            "version": {"number": 3, "by": {"displayName": "山田"}, "when": "2026-11-05T10:00:00.000+09:00"},
            "body": {"view": {"value": "<h2>概要</h2><p>QR 決済</p>"}},
            "children": {"attachment": {"results": [{"id": "att9", "title": "仕様.pdf", "extensions": {"mediaType": "application/pdf", "fileSize": 2048}}]}},
            "_links": {"webui": "/pages/viewpage.action?pageId=123"}
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/wiki/rest/api/content/123/child/comment"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"results": [
            {"body": {"view": {"value": "<p>了解</p>"}}, "history": {"createdBy": {"displayName": "田中"}, "createdDate": "2026-11-06T09:00:00.000+09:00"}}
        ]})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/jira/rest/api/2/issue/PAY-7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "key": "PAY-7",
            "fields": {"summary": "決済エラー", "status": {"name": "Open"}, "assignee": {"displayName": "山田"},
                "comment": {"comments": [{"author": {"displayName": "田中"}, "created": "2026-11-02T10:00:00.000+0900", "body": "raw"}]},
                "attachment": [{"id": "10001", "filename": "log.txt", "mimeType": "text/plain", "size": 10}]},
            "renderedFields": {"description": "<p>再現手順</p>", "comment": {"comments": [{"body": "<p>確認します</p>"}]}}
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/bitbucket/rest/api/1.0/projects/TP/repos/pos/raw/src/pay.rs"))
        .respond_with(ResponseTemplate::new(200).insert_header("content-type", "text/plain").set_body_string("fn pay() {}\n"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/bitbucket/rest/api/1.0/projects/TP/repos/pos/raw/src"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/bitbucket/rest/api/1.0/projects/TP/repos/pos/files/src"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"values": ["pay.rs", "lib/a.rs"], "isLastPage": true})))
        .mount(&server)
        .await;
    let cfg = cfg(&server.uri());

    let files = FileServer::new(None);
    let page = read(&cfg, &files, &SharePoint::default(), "confluence:123", 0, &|_, _| {}).await.unwrap();
    assert!(page.starts_with("# 決済設計\nSpace: 開発 · Path: TOP\nVersion 3, 山田 2026-11-05\n"), "{page}");
    assert!(page.contains("## 概要\n"), "{page}");
    assert!(page.contains("- 仕様.pdf (application/pdf, 2 KB) — id confluence:att9"), "{page}");
    assert!(page.contains("### 田中 2026-11-06\n了解"), "{page}");

    let issue = read(&cfg, &files, &SharePoint::default(), "jira:PAY-7", 0, &|_, _| {}).await.unwrap();
    assert!(issue.starts_with("# PAY-7: 決済エラー\nStatus: Open\nAssignee: 山田\n"), "{issue}");
    assert!(issue.contains("## Description\n再現手順"), "{issue}");
    assert!(issue.contains("### 田中 2026-11-02\n確認します"), "{issue}");
    assert!(issue.contains("- log.txt (text/plain, 1 KB) — id jira-attachment:10001"), "{issue}");

    let file = read(&cfg, &files, &SharePoint::default(), "bitbucket:TP/pos/src/pay.rs", 0, &|_, _| {}).await.unwrap();
    assert!(file.ends_with("\n1\tfn pay() {}\n"), "{file}");
    let folder = read(&cfg, &files, &SharePoint::default(), "bitbucket:TP/pos/src", 0, &|_, _| {}).await.unwrap();
    assert!(folder.contains("- bitbucket:TP/pos/src/pay.rs\n- bitbucket:TP/pos/src/lib/a.rs"), "{folder}");

    let mut cfg = cfg.clone();
    cfg.jira.token.clear();
    assert!(read(&cfg, &files, &SharePoint::default(), "jira:X-1", 0, &|_, _| {}).await.unwrap_err().contains("not connected"));
}

#[test]
fn bitbucket_branches_commits_and_pull_requests_are_understood() {
    use bitbucket::What;
    let cfg = cfg("https://at.example.test");
    let base = "https://at.example.test/bitbucket/projects/TP/repos/pos";
    let develop = Some("refs/heads/develop");
    assert_eq!(parse("bitbucket:TP/pos/src/a.cpp?at=refs/heads/develop", &cfg), Ok(bb("src/a.cpp", develop)));
    assert_eq!(parse(&format!("{base}/browse/src/a.cpp?at=refs%2Fheads%2Fdevelop"), &cfg), Ok(bb("src/a.cpp", develop)));
    assert_eq!(parse(&format!("{base}/browse"), &cfg), Ok(bb("", None)));
    assert_eq!(parse("bitbucket-branches:TP/pos", &cfg), Ok(bb_what(What::Branches)));
    assert_eq!(parse(&format!("{base}/branches"), &cfg), Ok(bb_what(What::Branches)));
    let ini = What::Commits { path: "SampleApp/SampleApp.ini".into(), at: Some("develop".into()) };
    assert_eq!(parse("bitbucket-commits:TP/pos/SampleApp/SampleApp.ini?at=develop", &cfg), Ok(bb_what(ini)));
    assert_eq!(parse("bitbucket-commits:TP/pos", &cfg), Ok(bb_what(What::Commits { path: String::new(), at: None })));
    let on_develop = What::Commits { path: String::new(), at: develop.map(Into::into) };
    assert_eq!(parse(&format!("{base}/commits?until=refs%2Fheads%2Fdevelop&merges=include"), &cfg), Ok(bb_what(on_develop)));
    assert_eq!(parse("bitbucket-commit:TP/pos/0a1b2c3d4e", &cfg), Ok(bb_what(What::Commit("0a1b2c3d4e".into()))));
    assert_eq!(parse(&format!("{base}/commits/0a1b2c3d4e#src/a.cpp"), &cfg), Ok(bb_what(What::Commit("0a1b2c3d4e".into()))));
    assert_eq!(parse("bitbucket-pr:TP/pos/571", &cfg), Ok(bb_what(What::PullRequest(571))));
    assert_eq!(parse(&format!("{base}/pull-requests/571/commits"), &cfg), Ok(bb_what(What::PullRequest(571))));
    // Pages that cannot be read are refused, not taken for a file named "pull-requests".
    let all = What::PullRequests { state: "ALL".into(), filter: None };
    assert_eq!(parse(&format!("{base}/pull-requests"), &cfg), Ok(bb_what(all)));
    assert!(parse(&format!("{base}/compare"), &cfg).is_err());
    assert!(parse("bitbucket-commit:TP/pos/main", &cfg).is_err());
    assert!(parse("bitbucket-pr:TP/pos/x", &cfg).is_err());
    assert!(parse("bitbucket-branches:TP/pos/extra", &cfg).is_err());
}

#[tokio::test]
async fn bitbucket_branches_history_and_pull_requests_are_read() {
    let server = MockServer::start().await;
    let api = "/bitbucket/rest/api/1.0/projects/TP/repos/pos";
    let ok = |body: serde_json::Value| ResponseTemplate::new(200).set_body_json(body);
    let page = |values: serde_json::Value| json!({"values": values, "isLastPage": true});
    let commit = json!({
        "id": "abc1234567", "author": {"name": "tanaka", "displayName": "田中"}, "committer": {"name": "tanaka"},
        "authorTimestamp": 1794700000000u64, "message": "ABC100 削除条件に X1 を追加\n\nPROJ20-110", "parents": [{"id": "ffff000"}]
    });
    let merge = json!({"id": "eeee111", "author": {"name": "sato"}, "message": "Merge", "parents": [{"id": "1"}, {"id": "2"}]});
    let mock = |at: String| Mock::given(method("GET")).and(path(at));

    // A file and a folder on a branch.
    mock(format!("{api}/raw/src/a.cpp"))
        .and(query_param("at", "refs/heads/develop"))
        .respond_with(ResponseTemplate::new(200).insert_header("content-type", "text/plain").set_body_string("int x;\n"))
        .mount(&server)
        .await;
    let tree = "100644 blob 0123456789abcdef0123456789abcdef01234567\ta.cpp\n";
    mock(format!("{api}/raw/src")).respond_with(ResponseTemplate::new(200).set_body_string(tree)).mount(&server).await;
    mock(format!("{api}/files/src"))
        .and(query_param("at", "refs/heads/develop"))
        .respond_with(ok(json!({"values": ["a.cpp"], "isLastPage": true})))
        .mount(&server)
        .await;
    // Branches.
    let latest = json!({"author": {"displayName": "田中"}, "authorTimestamp": 1794700000000u64, "message": "X1 を許可\n詳細"});
    mock(format!("{api}/branches"))
        .and(query_param("orderBy", "MODIFICATION"))
        .respond_with(ok(page(json!([
            {"displayId": "develop", "isDefault": false, "metadata": {"com.atlassian.bitbucket.server.bitbucket-branch:latest-commit-metadata": latest}},
            {"displayId": "master", "isDefault": true, "latestCommit": "0123456789abcdef"}
        ]))))
        .mount(&server)
        .await;
    // Commits touching a file, in two pages.
    mock(format!("{api}/commits"))
        .and(query_param("path", "SampleApp/SampleApp.ini"))
        .and(query_param("until", "develop"))
        .and(query_param("start", "0"))
        .and(query_param("limit", "300"))
        .respond_with(ok(json!({"values": [commit], "isLastPage": false, "nextPageStart": 1})))
        .mount(&server)
        .await;
    mock(format!("{api}/commits"))
        .and(query_param("start", "1"))
        .and(query_param("limit", "299"))
        .respond_with(ok(page(json!([merge]))))
        .mount(&server)
        .await;
    // One commit.
    mock(format!("{api}/commits/abc123")).respond_with(ok(commit.clone())).mount(&server).await;
    mock(format!("{api}/commits/abc1234567/pull-requests"))
        .respond_with(ok(page(json!([{"id": 571, "title": "X1 対応", "state": "MERGED"}]))))
        .mount(&server)
        .await;
    let changes = page(json!([
        {"path": {"toString": "SampleApp/a.cpp"}, "type": "MODIFY"},
        {"path": {"toString": "b.cpp"}, "srcPath": {"toString": "old.cpp"}, "type": "MOVE"}
    ]));
    mock(format!("{api}/commits/abc1234567/changes")).respond_with(ok(changes.clone())).mount(&server).await;
    let diff = json!({"diffs": [
        {"source": {"toString": "SampleApp/a.cpp"}, "destination": {"toString": "SampleApp/a.cpp"}, "hunks": [{
            "sourceLine": 10, "sourceSpan": 2, "destinationLine": 10, "destinationSpan": 2, "segments": [
                {"type": "CONTEXT", "lines": [{"line": "if (code == X2)"}]},
                {"type": "REMOVED", "lines": [{"line": "  del();"}]},
                {"type": "ADDED", "lines": [{"line": "  if (x1) del();"}]}
            ]}]},
        {"source": null, "destination": {"toString": "new.bin"}, "binary": true}
    ]});
    mock(format!("{api}/commits/abc1234567/diff")).and(query_param("withComments", "false")).respond_with(ok(diff)).mount(&server).await;
    // A pull request.
    mock(format!("{api}/pull-requests/571"))
        .respond_with(ok(json!({
            "id": 571, "title": "X1 対応", "state": "MERGED", "author": {"user": {"displayName": "田中"}},
            "createdDate": 1794700000000u64, "updatedDate": 1794700000000u64, "closedDate": 1794700000000u64,
            "fromRef": {"displayId": "feature/x1"}, "toRef": {"displayId": "develop"},
            "reviewers": [{"user": {"displayName": "佐藤"}, "status": "APPROVED"}],
            "properties": {"mergeCommit": {"id": "9999aaaa"}}, "description": "PROJ20-110"
        })))
        .mount(&server)
        .await;
    mock(format!("{api}/pull-requests/571/commits")).respond_with(ok(page(json!([commit])))).mount(&server).await;
    mock(format!("{api}/pull-requests/571/changes")).respond_with(ok(changes)).mount(&server).await;
    mock(format!("{api}/pull-requests/571/diff")).respond_with(ok(json!({"diffs": [], "truncated": true}))).mount(&server).await;
    let cfg = cfg(&server.uri());
    let files = FileServer::new(None);
    let sharepoint = SharePoint::default();
    let get = |id: &'static str| read(&cfg, &files, &sharepoint, id, 0, &|_, _| {});

    let file = get("bitbucket:TP/pos/src/a.cpp?at=refs/heads/develop").await.unwrap();
    assert!(file.starts_with("# TP/pos: src/a.cpp (at refs/heads/develop)\n"), "{file}");
    assert!(file.contains("/browse/src/a.cpp?at=refs%2Fheads%2Fdevelop\n") && file.ends_with("\n1\tint x;\n"), "{file}");
    let folder = get("bitbucket:TP/pos/src?at=refs/heads/develop").await.unwrap();
    assert!(folder.contains("- bitbucket:TP/pos/src/a.cpp?at=refs/heads/develop\n"), "{folder}");

    let missing = get("bitbucket-commits:TP/pos?at=develop").await.unwrap_err();
    assert!(missing.ends_with("no such path, or no branch, tag or commit \"develop\" (the branches: bitbucket-branches:TP/pos, the tags: bitbucket-tags:TP/pos)"), "{missing}");

    let branches = get("bitbucket-branches:TP/pos").await.unwrap();
    assert!(branches.contains(" 田中: X1 を許可\n"), "{branches}");
    assert!(branches.contains("- master (default) — latest commit 0123456789a\n"), "{branches}");

    let commits = get("bitbucket-commits:TP/pos/SampleApp/SampleApp.ini?at=develop").await.unwrap();
    assert!(commits.starts_with("# TP/pos — 2 commit(s) on develop that touch SampleApp/SampleApp.ini, newest first\n"), "{commits}");
    assert!(commits.contains(" 田中 · bitbucket-commit:TP/pos/abc1234567\n  ABC100 削除条件に X1 を追加\n  \n  PROJ20-110\n"), "{commits}");
    assert!(commits.contains("sato · bitbucket-commit:TP/pos/eeee111 (merge)\n  Merge\n"), "{commits}");
    assert!(!commits.contains("Only the newest"), "{commits}");

    let one = get("bitbucket-commit:TP/pos/abc123").await.unwrap();
    assert!(one.starts_with("# TP/pos commit abc1234567\nAuthor: 田中 "), "{one}");
    assert!(!one.contains("Committer:"), "{one}");
    assert!(one.contains("Parents: bitbucket-commit:TP/pos/ffff000\nPull request: #571 X1 対応 (MERGED) — bitbucket-pr:TP/pos/571\n"), "{one}");
    assert!(one.contains("## Changed files (2)\n- MODIFY SampleApp/a.cpp\n- MOVE old.cpp → b.cpp\n"), "{one}");
    assert!(one.contains("--- a/SampleApp/a.cpp\n+++ b/SampleApp/a.cpp\n@@ -10,2 +10,2 @@\n if (code == X2)\n-  del();\n+  if (x1) del();\n"), "{one}");
    assert!(one.contains("--- /dev/null\n+++ b/new.bin\n(binary file)\n"), "{one}");

    let pr = get("bitbucket-pr:TP/pos/571").await.unwrap();
    assert!(pr.starts_with("# TP/pos pull request #571: X1 対応\nState: MERGED · Author: 田中\n"), "{pr}");
    assert!(pr.contains("Branches: feature/x1 → develop\nReviewers: 佐藤 (APPROVED)\nMerge commit: bitbucket-commit:TP/pos/9999aaaa\n"), "{pr}");
    assert!(pr.contains("## Description\nPROJ20-110\n\n## Commits (1)\n"), "{pr}");
    assert!(pr.contains("## Changed files (2)\n") && pr.contains("(Bitbucket cut the diff short"), "{pr}");
}

#[test]
fn more_bitbucket_ids_and_links_are_understood() {
    use bitbucket::What;
    let cfg = cfg("https://at.example.test");
    let site = "https://at.example.test/bitbucket";
    let repos = |project: &str| Target::Bitbucket { project: project.into(), repo: String::new(), what: What::Repos };
    let prs = |state: &str, filter: Option<&str>| bb_what(What::PullRequests { state: state.into(), filter: filter.map(Into::into) });
    assert_eq!(parse("bitbucket-repos:", &cfg), Ok(repos("")));
    assert_eq!(parse("bitbucket-repos:TP", &cfg), Ok(repos("TP")));
    assert_eq!(parse(&format!("{site}/projects"), &cfg), Ok(repos("")));
    assert_eq!(parse(&format!("{site}/projects/TP"), &cfg), Ok(repos("TP")));
    assert_eq!(parse(&format!("{site}/users/a.b_c"), &cfg), Ok(repos("~A.B_C")));
    let personal = Target::Bitbucket { project: "~A.B_C".into(), repo: "tool".into(), what: What::Path { path: "README.md".into(), at: None } };
    assert_eq!(parse(&format!("{site}/users/a.b_c/repos/tool/browse/README.md"), &cfg), Ok(personal));
    assert_eq!(parse("bitbucket-prs:TP/pos", &cfg), Ok(prs("ALL", None)));
    assert_eq!(parse("bitbucket-prs:TP/pos?state=merged&q=X1 ABC100", &cfg), Ok(prs("MERGED", Some("X1 ABC100"))));
    assert!(parse("bitbucket-prs:TP/pos?state=nope", &cfg).is_err());
    assert_eq!(parse(&format!("{site}/projects/TP/repos/pos/pull-requests?state=OPEN"), &cfg), Ok(prs("OPEN", None)));
    assert_eq!(parse("bitbucket-tags:TP/pos", &cfg), Ok(bb_what(What::Tags)));
    let compare = bb_what(What::Compare { from: "feature/x".into(), to: "master".into() });
    assert_eq!(parse("bitbucket-compare:TP/pos?from=feature/x&to=master", &cfg), Ok(compare.clone()));
    let link = format!("{site}/projects/TP/repos/pos/compare/commits?sourceBranch=feature%2Fx&targetBranch=master");
    assert_eq!(parse(&link, &cfg), Ok(compare));
    assert!(parse("bitbucket-compare:TP/pos?from=a", &cfg).is_err());
}

#[test]
fn confluence_tiny_and_display_links_are_understood() {
    let cfg = cfg("https://at.example.test");
    let wiki = "https://at.example.test/wiki";
    assert_eq!(parse(&format!("{wiki}/x/_AO6D"), &cfg), Ok(Target::Confluence("213517304".into())));
    let page = Target::ConfluenceTitle { space: "CNXFILE".into(), title: "3-6_地方 交通".into(), day: None };
    assert_eq!(parse(&format!("{wiki}/display/CNXFILE/3-6_%E5%9C%B0%E6%96%B9+%E4%BA%A4%E9%80%9A"), &cfg), Ok(page));
    let blog = Target::ConfluenceTitle { space: "DEV".into(), title: "SBOM".into(), day: Some("2026-10-26".into()) };
    assert_eq!(parse(&format!("{wiki}/display/DEV/2026/10/26/SBOM"), &cfg), Ok(blog));
    assert!(parse(&format!("{wiki}/x/"), &cfg).is_err());
}

#[tokio::test]
async fn bitbucket_lists_compare_and_zips_are_read() {
    let server = MockServer::start().await;
    let api = "/bitbucket/rest/api/1.0";
    let ok = |body: serde_json::Value| ResponseTemplate::new(200).set_body_json(body);
    let page = |values: serde_json::Value| json!({"values": values, "isLastPage": true});
    let mock = |at: String| Mock::given(method("GET")).and(path(at));
    mock(format!("{api}/repos"))
        .respond_with(ok(page(json!([
            {"slug": "pos", "name": "pos", "project": {"key": "TP", "name": "決済"}, "description": "POS アプリ"},
            {"slug": "old", "name": "Old Tool", "project": {"key": "TP", "name": "決済"}, "archived": true},
            {"slug": "x", "name": "x", "project": {"key": "~A.B", "name": "A B"}}
        ]))))
        .mount(&server)
        .await;
    mock(format!("{api}/projects/TP/repos/pos/pull-requests"))
        .and(query_param("state", "MERGED"))
        .and(query_param("filterText", "X1"))
        .respond_with(ok(page(json!([{"id": 658, "title": "X1 対応", "state": "MERGED", "author": {"user": {"displayName": "鈴木"}},
            "fromRef": {"displayId": "feature/t"}, "toRef": {"displayId": "develop"}, "updatedDate": 1794700000000u64}]))))
        .mount(&server)
        .await;
    mock(format!("{api}/projects/TP/repos/pos/tags"))
        .respond_with(ok(page(json!([{"displayId": "v1.0", "latestCommit": "abc123"}]))))
        .mount(&server)
        .await;
    mock(format!("{api}/projects/TP/repos/pos/compare/commits"))
        .and(query_param("from", "feature/t"))
        .and(query_param("to", "master"))
        .respond_with(ok(page(json!([{"id": "abc123", "author": {"name": "s"}, "message": "X2 も", "parents": [{"id": "1"}]}]))))
        .mount(&server)
        .await;
    mock(format!("{api}/projects/TP/repos/pos/compare/changes"))
        .respond_with(ok(page(json!([{"path": {"toString": "a.cpp"}, "type": "MODIFY"}]))))
        .mount(&server)
        .await;
    mock(format!("{api}/projects/TP/repos/pos/compare/diff")).respond_with(ok(json!({"diffs": []}))).mount(&server).await;
    // A zip in a repository, and a file in it.
    let mut zip = std::io::Cursor::new(Vec::new());
    {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(&mut zip);
        writer.start_file("logs/a.log", zip::write::SimpleFileOptions::default()).unwrap();
        writer.write_all(b"X2 received").unwrap();
        writer.finish().unwrap();
    }
    mock(format!("{api}/projects/TP/repos/pos/raw/evidence.zip"))
        .respond_with(ResponseTemplate::new(200).insert_header("content-type", "application/zip").set_body_bytes(zip.into_inner()))
        .mount(&server)
        .await;
    let cfg = cfg(&server.uri());
    let files = FileServer::new(None);
    let sharepoint = SharePoint::default();
    let get = |id: &'static str| read(&cfg, &files, &sharepoint, id, 0, &|_, _| {});

    let all = get("bitbucket-repos:").await.unwrap();
    assert!(all.contains("\n## TP — 決済\n- bitbucket:TP/pos: POS アプリ\n- bitbucket:TP/old (Old Tool) (archived)\n\n## ~A.B — A B\n- bitbucket:~A.B/x\n"), "{all}");
    let prs = get("bitbucket-prs:TP/pos?state=merged&q=X1").await.unwrap();
    assert!(prs.contains("- #658 X1 対応 — MERGED · 鈴木 · feature/t → develop · updated 2026-"), "{prs}");
    assert!(prs.contains(" · bitbucket-pr:TP/pos/658\n"), "{prs}");
    let tags = get("bitbucket-tags:TP/pos").await.unwrap();
    assert!(tags.contains("- v1.0 — bitbucket-commit:TP/pos/abc123\n"), "{tags}");
    let compare = get("bitbucket-compare:TP/pos?from=feature/t&to=master").await.unwrap();
    assert!(compare.starts_with("# TP/pos — what feature/t has that master has not: 1 commit(s)\n"), "{compare}");
    assert!(compare.contains("bitbucket-commit:TP/pos/abc123\n  X2 も\n") && compare.contains("- MODIFY a.cpp\n"), "{compare}");

    let listing = get("bitbucket:TP/pos/evidence.zip").await.unwrap();
    assert!(listing.contains("the id bitbucket:TP/pos/evidence.zip!/<its path below>.\n\n- logs/a.log (1 KB)\n"), "{listing}");
    let log = get("bitbucket:TP/pos/evidence.zip!/logs/a.log").await.unwrap();
    assert!(log.contains("## logs/a.log (in evidence.zip)\n\nX2 received"), "{log}");
}

#[tokio::test]
async fn jira_fields_development_and_confluence_trees_are_read() {
    let server = MockServer::start().await;
    let ok = |body: serde_json::Value| ResponseTemplate::new(200).set_body_json(body);
    let mock = |at: &str| Mock::given(method("GET")).and(path(at.to_string()));
    mock("/jira/rest/api/2/issue/JT-110")
        .respond_with(ok(json!({
            "id": "83469", "key": "JT-110",
            "fields": {"summary": "ABC100", "status": {"name": "ToDo"}, "duedate": "2026-11-20",
                "assignee": {"name": "alice@example.com", "displayName": "Alice Example"},
                "customfield_10100": "JT-75", "customfield_10200": "0|i0b7e4:",
                "comment": {"comments": [{"author": {"name": "h@x", "displayName": "Bob Example"}, "created": "2026-11-04T10:00:00.000+0900", "body": "raw"}]}},
            "renderedFields": {"comment": {"comments": [{"body": "<p>確認</p>"}]}},
            "names": {"customfield_10100": "エピック リンク", "customfield_10200": "ランク"},
            "schema": {"customfield_10200": {"custom": "com.pyxis.greenhopper.jira:gh-lexo-rank"}},
            "changelog": {"histories": [{"created": "2026-11-05T09:00:00.000+0900", "author": {"displayName": "Bob Example"},
                "items": [{"field": "status", "fromString": "新規", "toString": "ToDo"}]}]}
        })))
        .mount(&server)
        .await;
    mock("/jira/rest/dev-status/1.0/issue/detail")
        .and(query_param("issueId", "83469"))
        .and(query_param("dataType", "repository"))
        .respond_with(ok(json!({"detail": [{"repositories": [{"url": "https://h/bitbucket/projects/MW/repos/uts/browse",
            "commits": [{"id": "e9645585", "author": {"name": "鈴木"}, "authorTimestamp": "2026-11-13T15:02:00.000+0900", "message": "X2 も削除\n詳細"}]}]}]})))
        .mount(&server)
        .await;
    mock("/jira/rest/dev-status/1.0/issue/detail")
        .and(query_param("dataType", "pullrequest"))
        .respond_with(ok(json!({"detail": [{"pullRequests": [{"id": "#658", "name": "ABC100", "status": "MERGED",
            "url": "https://h/bitbucket/projects/MW/repos/uts/pull-requests/658", "source": {"branch": "feature/t"}, "destination": {"branch": "develop"}}],
            "branches": [{"name": "feature/t", "url": "https://h/bitbucket/projects/MW/repos/uts/browse?at=feature/t"}]}]})))
        .mount(&server)
        .await;
    mock("/wiki/rest/api/content")
        .and(query_param("spaceKey", "CNX"))
        .and(query_param("title", "3-6 検閲"))
        .and(query_param("type", "page"))
        .respond_with(ok(json!({"results": [{"id": "500"}]})))
        .mount(&server)
        .await;
    mock("/wiki/rest/api/content/500")
        .respond_with(ok(json!({"id": "500", "type": "page", "title": "3-6 検閲", "space": {"name": "CNX"},
            "metadata": {"labels": {"results": [{"name": "lawson"}, {"name": "設計"}]}},
            "body": {"view": {"value": "<p>本文</p>"}}, "_links": {"webui": "/pages/viewpage.action?pageId=500"}})))
        .mount(&server)
        .await;
    mock("/wiki/rest/api/content/500/child/page")
        .respond_with(ok(json!({"results": [{"id": "501", "title": "3-6-1 条件"}, {"id": "502", "title": "3-6-2 切替"}]})))
        .mount(&server)
        .await;
    let cfg = cfg(&server.uri());
    let files = FileServer::new(None);

    let issue = read(&cfg, &files, &SharePoint::default(), "jira:JT-110", 0, &|_, _| {}).await.unwrap();
    assert!(issue.contains("Assignee: Alice Example\n") && issue.contains("Due: 2026-11-20\n"), "{issue}");
    assert!(issue.contains("エピック リンク: JT-75\n") && !issue.contains("ランク"), "{issue}");
    assert!(issue.contains("### Bob Example 2026-11-04\n確認"), "{issue}");
    assert!(issue.contains("## Development (Bitbucket)\nCommits:\n- 2026-11-13 15:02 鈴木 · bitbucket-commit:MW/uts/e9645585\n  X2 も削除\n"), "{issue}");
    assert!(issue.contains("Pull requests:\n- #658 ABC100 — MERGED · feature/t → develop · bitbucket-pr:MW/uts/658\n"), "{issue}");
    assert!(issue.contains("Branches:\n- feature/t — bitbucket-commits:MW/uts?at=feature/t\n"), "{issue}");
    assert!(issue.ends_with("## History (1)\n- 2026-11-05 09:00 Bob Example: status: 新規 → ToDo\n"), "{issue}");

    let link = format!("{}/wiki/display/CNX/3-6+%E6%A4%9C%E9%96%B2", server.uri());
    let page = read(&cfg, &files, &SharePoint::default(), &link, 0, &|_, _| {}).await.unwrap();
    assert!(page.contains("Labels: lawson, 設計\n"), "{page}");
    assert!(page.contains("## Child pages (2)\n- 3-6-1 条件 — id confluence:501\n- 3-6-2 切替 — id confluence:502\n"), "{page}");
}

#[tokio::test]
async fn files_without_text_and_files_asked_for_are_handed_over() {
    let server = MockServer::start().await;
    let raw = "/bitbucket/rest/api/1.0/projects/TP/repos/pos/raw";
    let file = |name: &str, kind: &str, bytes: &[u8]| {
        Mock::given(method("GET"))
            .and(path(format!("{raw}/{name}")))
            .respond_with(ResponseTemplate::new(200).insert_header("content-type", kind).set_body_bytes(bytes.to_vec()))
    };
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    let mut zip = std::io::Cursor::new(Vec::new());
    {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(&mut zip);
        writer.start_file("shots/b.png", zip::write::SimpleFileOptions::default()).unwrap();
        writer.write_all(png).unwrap();
        writer.finish().unwrap();
    }
    let zip = zip.into_inner();
    file("shot.png", "image/png", png).mount(&server).await;
    file("notes.txt", "text/plain", b"first\nsecond\n").mount(&server).await;
    file("evidence.zip", "application/zip", &zip).mount(&server).await;
    let cfg = cfg(&server.uri());
    let files = FileServer::new(None);
    let sharepoint = SharePoint::default();
    let dir = crate::testing::temp_dir("handed-over");
    let originals = Originals::new(Some(dir.clone()));
    let teams = Teams::at(None);
    let get = |id: &'static str, original: bool| super::read(&cfg, &files, &sharepoint, &teams, &originals, Asked { id, offset: 0, original }, &|_, _| {});

    // A picture has no text: the file itself, with the head the source gives every file.
    let shot = get("bitbucket:TP/pos/shot.png", false).await.unwrap();
    let saved = shot.file.clone().unwrap();
    assert!(shot.text.starts_with("# TP/pos: shot.png\n"), "{}", shot.text);
    assert!(shot.text.contains("This is not a kind of file that is made into text here"), "{}", shot.text);
    assert!(shot.text.contains(&format!("Saved on this computer: {} (1 KB)", saved.path.display())), "{}", shot.text);
    assert_eq!((saved.path.file_name().unwrap().to_str(), saved.picture), (Some("shot.png"), Some("image/png")));
    assert_eq!(std::fs::read(&saved.path).unwrap(), png);
    // Read again (from the kept texts): the file is told of again.
    assert_eq!(get("bitbucket:TP/pos/shot.png", false).await.unwrap(), shot);

    // A text file: its text, or the file when that is asked for. Neither is taken for the other.
    let text = get("bitbucket:TP/pos/notes.txt", false).await.unwrap();
    assert!(text.text.ends_with("\n1\tfirst\n2\tsecond\n") && text.file.is_none(), "{text:?}");
    let original = get("bitbucket:TP/pos/notes.txt", true).await.unwrap();
    let notes = original.file.clone().unwrap();
    assert!(original.text.contains("\n\nSaved on this computer: ") && !original.text.contains("first"), "{}", original.text);
    assert_eq!((std::fs::read(&notes.path).unwrap(), notes.picture), (b"first\nsecond\n".to_vec(), None));
    assert_eq!(get("bitbucket:TP/pos/notes.txt", false).await.unwrap(), text);
    assert_eq!(get("bitbucket:TP/pos/notes.txt", true).await.unwrap(), original);

    // A zip is listed, or handed over whole; a picture in it is handed over by itself.
    let listing = get("bitbucket:TP/pos/evidence.zip", false).await.unwrap();
    assert!(listing.text.contains("- shots/b.png (1 KB)\n") && listing.file.is_none(), "{listing:?}");
    let whole = get("bitbucket:TP/pos/evidence.zip", true).await.unwrap().file.unwrap();
    assert_eq!(std::fs::read(&whole.path).unwrap(), zip);
    let inner = get("bitbucket:TP/pos/evidence.zip!/shots/b.png", false).await.unwrap();
    let b = inner.file.clone().unwrap();
    assert!(inner.text.contains("## shots/b.png (in evidence.zip)\n\nThis is not a kind of file"), "{}", inner.text);
    assert_eq!((b.path.file_name().unwrap().to_str(), b.picture), (Some("b.png"), Some("image/png")));
    assert!(b.path.parent() != saved.path.parent() && b.path.parent() != whole.path.parent());

    // A note of a file that is gone is not given again: the file is fetched and saved anew.
    std::fs::remove_file(&saved.path).unwrap();
    let anew = get("bitbucket:TP/pos/shot.png", false).await.unwrap();
    assert!(anew.file.unwrap().path.exists());

    // Nowhere to save: an error as before, and the text whatever is asked for.
    let nowhere = Originals::default();
    let teams = Teams::at(None);
    let get = |id: &'static str, original: bool| super::read(&cfg, &files, &sharepoint, &teams, &nowhere, Asked { id, offset: 0, original }, &|_, _| {});
    std::fs::remove_dir_all(&dir).unwrap(); // the kept notes go with their files
    assert!(get("bitbucket:TP/pos/shot.png", false).await.unwrap_err().contains("not a kind of file that can be read as text"));
    assert_eq!(get("bitbucket:TP/pos/notes.txt", true).await.unwrap(), text);
}
