use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use serde_json::json;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

fn settings(url: &str) -> config::SharePoint {
    config::SharePoint { url: url.into(), connected: true }
}

/// A SharePoint logged in with the cookie "FedAuth=good".
fn logged_in(url: &str) -> SharePoint {
    let sharepoint = SharePoint::default();
    sharepoint.sign_in(url, "FedAuth=good".into());
    sharepoint
}

/// What SharePoint answers a request without a session it accepts.
fn nobody() -> ResponseTemplate {
    ResponseTemplate::new(403).insert_header("X-Forms_Based_Auth_Required", "https://login.example/")
}

fn row(cells: &[(&str, &str)]) -> serde_json::Value {
    json!({"Cells": cells.iter().map(|(key, value)| json!({"Key": key, "Value": value})).collect::<Vec<_>>()})
}

#[test]
fn ids_and_links_name_places() {
    let cfg = settings("https://corp.sharepoint.com");
    let place = |path: &str| Target::Place(Place::of(&cfg, path));
    let parsed = |id: &str| parse_id(id, &cfg);
    assert_eq!(parsed("sharepoint:/sites/dev/Shared Documents/設計書.xlsx"), Some(place("/sites/dev/Shared Documents/設計書.xlsx")));
    assert_eq!(parsed("SharePoint: sites/dev/ "), Some(place("/sites/dev")));
    assert_eq!(parsed("jira:AB-1"), None);
    assert_eq!(parsed("https://other.example/sites/dev"), None);
    // OneDrive's paths are on its own host.
    let personal = Place::of(&cfg, "/personal/yuan_corp_com/Documents/a.pptx");
    assert_eq!(personal.url(), "https://corp-my.sharepoint.com/personal/yuan_corp_com/Documents/a.pptx");
    assert_eq!(personal.id(), "sharepoint:/personal/yuan_corp_com/Documents/a.pptx");
    assert_eq!(parsed("https://corp-my.sharepoint.com/personal/yuan_corp_com/Documents/a.pptx"), Some(Target::Place(personal)));
    // The address of a file, encoded.
    let file = parsed("https://corp.sharepoint.com/sites/dev/Shared%20Documents/%E8%A8%AD%E8%A8%88%E6%9B%B8.xlsx?web=1");
    assert_eq!(file, Some(place("/sites/dev/Shared Documents/設計書.xlsx")));
    assert_eq!(Place::of(&cfg, "/sites/dev/Shared Documents/設計書.xlsx").url(), "https://corp.sharepoint.com/sites/dev/Shared%20Documents/%E8%A8%AD%E8%A8%88%E6%9B%B8.xlsx");
    // Sharing links: with the path in them, or a token only SharePoint can resolve.
    assert_eq!(parsed("https://corp.sharepoint.com/:x:/r/sites/dev/Shared%20Documents/a.xlsx?d=w1&csf=1"), Some(place("/sites/dev/Shared Documents/a.xlsx")));
    let token = "https://corp.sharepoint.com/:f:/s/dev/EabcDEF?e=x1";
    assert_eq!(parsed(token), Some(Target::Share(token.into())));
    // What the browser shows: an open Office file, a folder in a library's view, a list item.
    let open = parsed("https://corp.sharepoint.com/sites/dev/_layouts/15/Doc.aspx?sourcedoc=%7BAB-12%7D&file=a.xlsx&action=default");
    assert_eq!(open, Some(Target::Document { web: "https://corp.sharepoint.com/sites/dev".into(), id: "AB-12".into() }));
    let view = parsed("https://corp.sharepoint.com/sites/dev/Shared%20Documents/Forms/AllItems.aspx?id=%2Fsites%2Fdev%2FShared%20Documents%2F%E4%BB%95%E6%A7%98&viewid=1");
    assert_eq!(view, Some(place("/sites/dev/Shared Documents/仕様")));
    let mine = parsed("https://corp-my.sharepoint.com/personal/yuan_corp_com/_layouts/15/onedrive.aspx?id=%2Fpersonal%2Fyuan_corp_com%2FDocuments%2Fmemo");
    assert_eq!(mine, Some(place("/personal/yuan_corp_com/Documents/memo")));
    let item = Target::ListItem { list: Place::of(&cfg, "/sites/dev/Lists/Tasks"), id: 12 };
    assert_eq!(parsed("https://corp.sharepoint.com/sites/dev/Lists/Tasks/DispForm.aspx?ID=12"), Some(item.clone()));
    assert_eq!(parsed("sharepoint:/sites/dev/Lists/Tasks/DispForm.aspx?ID=12"), Some(item.clone()));
    assert_eq!(parsed("sharepoint:/sites/dev/Lists/Tasks/12_.000"), Some(item.clone()));
    assert_eq!(parsed("https://corp.sharepoint.com/sites/dev/Lists/Tasks/12_.000"), Some(item));
    assert_eq!(parsed("sharepoint:/sites/dev/Lists/Tasks/AllItems.aspx?ID=12"), Some(place("/sites/dev/Lists/Tasks/AllItems.aspx")));
    assert_eq!(parsed("https://corp.sharepoint.com/_layouts/15/sharepoint.aspx"), None);
    // The top site, and an address that is not SharePoint Online's (no OneDrive beside it).
    assert_eq!(Place::of(&cfg, "/").id(), "sharepoint:/");
    assert_eq!(Place::of(&cfg, "").url(), "https://corp.sharepoint.com");
    assert_eq!(onedrive("http://127.0.0.1:8080"), None);
    assert_eq!(share_id_of("https://corp.sharepoint.com/a b"), "u!aHR0cHM6Ly9jb3JwLnNoYXJlcG9pbnQuY29tL2EgYg");
}

fn share_id_of(link: &str) -> String {
    use base64::Engine;
    format!("u!{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(link))
}

#[tokio::test]
async fn search_lists_what_was_found_with_ids() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("GET"))
        .and(path("/_api/search/query"))
        .and(query_param("querytext", "'設計書 author:\"O''Neil\"'"))
        .and(query_param("rowlimit", "5"))
        .and(header("cookie", "FedAuth=good"))
        .and(header("user-agent", concat!("Mozilla/5.0 (compatible; tachyon-to-api/", env!("CARGO_PKG_VERSION"), ")")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"PrimaryQueryResult": {"RelevantResults": {
            "TotalRows": 35854,
            "Table": {"Rows": [
                row(&[
                    ("Title", "Book1"),
                    ("Path", &format!("{base}/sites/dev/Shared Documents/総合 試験/設計書.xlsx")),
                    ("DefaultEncodingURL", &format!("{base}/sites/dev/Shared%20Documents/%E7%B7%8F%E5%90%88%20%E8%A9%A6%E9%A8%93/%E8%A8%AD%E8%A8%88%E6%9B%B8.xlsx")),
                    ("FileExtension", "xlsx"),
                    ("LastModifiedTime", "2026-11-19T10:26:57.0000000Z"),
                    ("ModifiedBy", "Alice Example"),
                    ("HitHighlightedSummary", "結合 <c0>設計書</c0> の<ddd/>一覧"),
                    ("SiteTitle", "開発"),
                    ("contentclass", "STS_ListItem_DocumentLibrary"),
                    ("IsContainer", "false"),
                ]),
                row(&[
                    ("Title", "お知らせ"),
                    ("Path", &format!("{base}/sites/notice/SitePages/News.aspx")),
                    ("FileExtension", "aspx"),
                    ("contentclass", "STS_ListItem_WebPageLibrary"),
                ]),
                row(&[
                    ("Title", "机の移動"),
                    ("Path", &format!("{base}/sites/dev/Lists/Tasks/DispForm.aspx?ID=7")),
                    ("FileExtension", "aspx"),
                    ("contentclass", "STS_ListItem_Tasks"),
                ]),
                row(&[("Title", "Elsewhere"), ("Path", "https://other.example/x.docx"), ("FileExtension", "docx"), ("contentclass", "STS_ListItem_DocumentLibrary")]),
            ]},
        }}})))
        .mount(&server)
        .await;

    let text = logged_in(&base).search(&settings(&base), "設計書 author:\"O'Neil\"", 5).await.unwrap();
    let expected = "## SharePoint — 35854 result(s), showing 4
1. [xlsx] 設計書.xlsx — 開発 · 2026-11-19 · Alice Example
   id: sharepoint:/sites/dev/Shared Documents/総合 試験/設計書.xlsx
   結合 設計書 の…一覧
2. [page] お知らせ
   id: sharepoint:/sites/notice/SitePages/News.aspx
3. [list item] 机の移動
   id: sharepoint:/sites/dev/Lists/Tasks/DispForm.aspx?ID=7
4. [docx] Elsewhere
   https://other.example/x.docx
";
    assert_eq!(text, expected);
}

#[tokio::test]
async fn a_refused_session_is_renewed_once() {
    let server = MockServer::start().await;
    let base = server.uri();
    let who = |cookie: &'static str| Mock::given(method("GET")).and(path("/_api/web/currentuser")).and(header("cookie", cookie));
    who("FedAuth=new").respond_with(ResponseTemplate::new(200).set_body_json(json!({"Title": "Alice Example"}))).mount(&server).await;
    Mock::given(method("GET")).and(path("/_api/web/currentuser")).respond_with(nobody()).mount(&server).await;
    let cfg = settings(&base);
    let connected = |name: &str| Check::Connected(Identity { name: name.into(), slug: None });

    // Nothing renews it: the session is not accepted, and that is it.
    let sharepoint = SharePoint::default();
    sharepoint.sign_in(&base, "FedAuth=old".into());
    assert_eq!(sharepoint.check(&cfg).await, Check::Invalid);
    assert_eq!(SharePoint::identity(&base, "FedAuth=old").await, Ok(None));
    assert_eq!(SharePoint::identity(&base, "FedAuth=new").await.unwrap().unwrap().name, "Alice Example");

    // With a way to log in again, the refused request is sent again with the new session.
    let renewals = Arc::new(AtomicUsize::new(0));
    let sharepoint = SharePoint::default();
    let count = renewals.clone();
    sharepoint.renew_with(Arc::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok("FedAuth=new".to_string()) })
    }));
    sharepoint.sign_in(&base, "FedAuth=old".into());
    assert_eq!(sharepoint.check(&cfg).await, connected("Alice Example"));
    assert_eq!(sharepoint.check(&cfg).await, connected("Alice Example"));
    assert_eq!(renewals.load(Ordering::SeqCst), 1);
    // No session at all (the app just started): the same.
    sharepoint.sign_out();
    assert_eq!(sharepoint.check(&cfg).await, connected("Alice Example"));
    assert_eq!(renewals.load(Ordering::SeqCst), 2);

    // A renewal that fails is not tried again right away.
    let failures = Arc::new(AtomicUsize::new(0));
    let sharepoint = SharePoint::default();
    let count = failures.clone();
    sharepoint.renew_with(Arc::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Err("the login page waits for the user".to_string()) })
    }));
    assert_eq!(sharepoint.check(&cfg).await, Check::Invalid);
    assert_eq!(sharepoint.check(&cfg).await, Check::Invalid);
    assert_eq!(failures.load(Ordering::SeqCst), 1);
    let error: String = sharepoint.search(&cfg, "x", 1).await.unwrap_err();
    assert!(error.contains("connect it again on the Connections page"), "{error}");
    // Nothing answers there.
    assert!(matches!(logged_in("http://127.0.0.1:9").check(&settings("http://127.0.0.1:9")).await, Check::Unreachable(_)));
}

#[tokio::test]
async fn files_folders_sites_pages_and_list_items_are_read() {
    let server = MockServer::start().await;
    let base = server.uri();
    let cfg = settings(&base);
    let sharepoint = logged_in(&base);
    let shared = |address: &str| format!("/_api/v2.0/shares/{}/driveItem", share_id_of(address));
    let json_at = |at: String, body: serde_json::Value| Mock::given(method("GET")).and(path(at)).respond_with(ResponseTemplate::new(200).set_body_json(body));

    // A file: its download link needs no session.
    let file = format!("{base}/sites/dev/Shared%20Documents/%E4%BB%95%E6%A7%98/memo.txt");
    json_at(shared(&file), json!({
        "name": "memo.txt", "size": 2048, "file": {},
        "lastModifiedDateTime": "2026-11-19T10:26:57Z",
        "lastModifiedBy": {"user": {"displayName": "Alice Example"}},
        "@content.downloadUrl": format!("{base}/download/memo?tempauth=t"),
    }))
    .mount(&server)
    .await;
    Mock::given(method("GET"))
        .and(path("/download/memo"))
        .respond_with(ResponseTemplate::new(200).insert_header("content-type", "text/plain").set_body_string("決済の仕様メモ"))
        .mount(&server)
        .await;
    let (text, keep) = sharepoint.read(&cfg, &parse_id("sharepoint:/sites/dev/Shared Documents/仕様/memo.txt", &cfg).unwrap()).await.unwrap();
    assert!(keep);
    assert_eq!(text, format!("# memo.txt\nPath: sharepoint:/sites/dev/Shared Documents/仕様/memo.txt, 2 KB · modified 2026-11-19 by Alice Example\nLink: {file}\n\n決済の仕様メモ"));

    // A folder of a library: what is in it, folders first.
    let folder = format!("{base}/sites/dev/Shared%20Documents/%E4%BB%95%E6%A7%98");
    json_at(shared(&folder), json!({"name": "仕様", "folder": {"childCount": 2}})).mount(&server).await;
    json_at(format!("{}/children", shared(&folder)), json!({"value": [
        {"name": "memo.txt", "size": 2048, "file": {}, "lastModifiedDateTime": "2026-11-19T10:26:57Z"},
        {"name": "旧版", "folder": {"childCount": 3}},
    ]}))
    .mount(&server)
    .await;
    let (text, keep) = sharepoint.read(&cfg, &parse_id(&folder, &cfg).unwrap()).await.unwrap();
    assert!(!keep);
    let expected = format!(
        "# 仕様 — 1 folder(s), 1 file(s)\nPath: sharepoint:/sites/dev/Shared Documents/仕様\nLink: {folder}\n\n\
- [folder] sharepoint:/sites/dev/Shared Documents/仕様/旧版 (3 inside)\n\
- sharepoint:/sites/dev/Shared Documents/仕様/memo.txt, 2 KB · 2026-11-19\n"
    );
    assert_eq!(text, expected);

    // A site is nothing of a library: its libraries and the sites under it.
    let site = format!("{base}/sites/dev");
    Mock::given(method("GET")).and(path(shared(&site))).respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": {"code": "invalidRequest", "message": "no"}}))).mount(&server).await;
    let site_at = |at: &str| Mock::given(method("POST")).and(path(format!("{at}/_api/contextinfo"))).respond_with(ResponseTemplate::new(200).set_body_json(json!({"WebFullUrl": site})));
    site_at("/sites/dev").mount(&server).await;
    json_at("/sites/dev/_api/web".into(), json!({"Title": "開発", "Description": "開発チーム"})).mount(&server).await;
    json_at("/sites/dev/_api/v2.0/drives".into(), json!({"value": [{"name": "ドキュメント", "webUrl": format!("{base}/sites/dev/Shared%20Documents")}]})).mount(&server).await;
    json_at("/sites/dev/_api/web/webs".into(), json!({"value": [{"Title": "検証", "ServerRelativeUrl": "/sites/dev/qa"}]})).mount(&server).await;
    let (text, _) = sharepoint.read(&cfg, &parse_id("sharepoint:/sites/dev", &cfg).unwrap()).await.unwrap();
    let expected = format!(
        "# 開発\nSharePoint site · 開発チーム\nLink: {site}\n\n## Libraries\n- [library] sharepoint:/sites/dev/Shared Documents — ドキュメント\n\
- [pages] sharepoint:/sites/dev/SitePages\n\n## Sites under it\n- [site] sharepoint:/sites/dev/qa — 検証\n"
    );
    assert_eq!(text, expected);

    // The site's page library is no library of files: the site's own API lists it.
    let pages = format!("{base}/sites/dev/SitePages");
    Mock::given(method("GET")).and(path(shared(&pages))).respond_with(ResponseTemplate::new(400)).mount(&server).await;
    site_at("/sites/dev/SitePages").mount(&server).await;
    json_at(
        "/sites/dev/_api/web/GetFolderByServerRelativePath(decodedurl='%2Fsites%2Fdev%2FSitePages')".into(),
        json!({"Name": "SitePages", "Exists": true, "Folders": [{"Name": "Forms", "ItemCount": 1}], "Files": [{"Name": "News.aspx", "Length": "5120", "TimeLastModified": "2026-10-01T00:00:00Z"}]}),
    )
    .mount(&server)
    .await;
    let (text, _) = sharepoint.read(&cfg, &parse_id("sharepoint:/sites/dev/SitePages", &cfg).unwrap()).await.unwrap();
    assert!(text.ends_with("\n- sharepoint:/sites/dev/SitePages/News.aspx, 5 KB · 2026-10-01\n") && text.starts_with("# SitePages — 0 folder(s), 1 file(s)\n"), "{text}");

    // A page: the text of its canvas.
    json_at(
        "/sites/dev/_api/web/GetFileByServerRelativePath(decodedurl='%2Fsites%2Fdev%2FSitePages%2FNews.aspx')/ListItemAllFields".into(),
        json!({
            "Title": "お知らせ", "Description": "11 月の予定", "Modified": "2026-10-01T00:00:00Z",
            "CanvasContent1": "<div><div data-sp-canvascontrol=\"\"><div data-sp-rte=\"\"><h2>避難訓練</h2><p>11 月 25 日に行います。</p></div></div></div>",
        }),
    )
    .mount(&server)
    .await;
    let (text, keep) = sharepoint.read(&cfg, &parse_id("sharepoint:/sites/dev/SitePages/News.aspx", &cfg).unwrap()).await.unwrap();
    assert!(keep);
    assert!(text.starts_with(&format!("# お知らせ\nSharePoint page · modified 2026-10-01\nLink: {base}/sites/dev/SitePages/News.aspx\n\n")), "{text}");
    assert!(text.contains("避難訓練") && text.contains("11 月 25 日に行います。") && !text.contains("11 月の予定"), "{text}");

    // An item of a list: its fields, without SharePoint's bookkeeping.
    site_at("/sites/dev/Lists/Tasks").mount(&server).await;
    Mock::given(method("GET"))
        .and(path("/sites/dev/_api/web/GetList(@list)/items(7)/FieldValuesAsText"))
        .and(query_param("@list", "'/sites/dev/Lists/Tasks'"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "Title": "机の移動", "Status": "進行中", "OData__x62c5__x5f53_": "山田", "Body": "3 階へ\n金曜まで", "ContentTypeId": "0x01", "OData__UIVersionString": "1.0", "Empty": "",
        })))
        .mount(&server)
        .await;
    let (text, _) = sharepoint.read(&cfg, &parse_id("sharepoint:/sites/dev/Lists/Tasks/DispForm.aspx?ID=7", &cfg).unwrap()).await.unwrap();
    assert!(text.starts_with("# 机の移動\nItem 7 of the list Tasks\n"), "{text}");
    assert!(text.contains("Status: 進行中\n") && text.contains("担当: 山田\n") && text.contains("## Body\n3 階へ\n金曜まで\n"), "{text}");
    assert!(!text.contains("ContentTypeId") && !text.contains("UIVersion") && !text.contains("Empty"), "{text}");
    // With the list's own names for its fields: under those, and only the fields it shows.
    Mock::given(method("GET"))
        .and(path("/sites/dev/_api/web/GetList(@list)/fields"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"value": [
            {"Title": "状態", "InternalName": "Status"},
            {"Title": "担当者", "InternalName": "_x62c5__x5f53_"},
        ]})))
        .mount(&server)
        .await;
    let (text, _) = sharepoint.read(&cfg, &parse_id("sharepoint:/sites/dev/Lists/Tasks/7_.000", &cfg).unwrap()).await.unwrap();
    assert!(text.ends_with("\n\n状態: 進行中\n担当者: 山田\n") || text.ends_with("\n\n担当者: 山田\n状態: 進行中\n"), "{text}");

    // Something that is not there.
    let missing = format!("{base}/sites/dev/nothing.docx");
    Mock::given(method("GET")).and(path(shared(&missing))).respond_with(ResponseTemplate::new(404)).mount(&server).await;
    // The site answers at any address under it, and lists a folder that is not there as an empty one.
    site_at("/sites/dev/nothing.docx").mount(&server).await;
    json_at(
        "/sites/dev/_api/web/GetFolderByServerRelativePath(decodedurl='%2Fsites%2Fdev%2Fnothing.docx')".into(),
        json!({"Name": "nothing.docx", "Exists": false, "Folders": [], "Files": []}),
    )
    .mount(&server)
    .await;
    let error = sharepoint.read(&cfg, &parse_id(&missing, &cfg).unwrap()).await.unwrap_err();
    assert_eq!(error, "not found on SharePoint (or the user may not see it)");
    // The library itself, by its view's address: named by its place, not "root".
    let library = format!("{base}/sites/dev/Shared%20Documents");
    json_at(shared(&library), json!({"name": "root", "folder": {"childCount": 0}})).mount(&server).await;
    json_at(format!("{}/children", shared(&library)), json!({"value": []})).mount(&server).await;
    let (text, _) = sharepoint.read(&cfg, &parse_id(&format!("{library}/Forms/AllItems.aspx"), &cfg).unwrap()).await.unwrap();
    assert!(text.starts_with("# Shared Documents — 0 folder(s), 0 file(s)\nPath: sharepoint:/sites/dev/Shared Documents\n"), "{text}");
}
