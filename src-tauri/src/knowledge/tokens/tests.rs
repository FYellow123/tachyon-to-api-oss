use super::*;
use crate::knowledge::identity;
use wiremock::matchers::{body_json, body_string, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn tokens_are_created_and_revoked_with_the_session() {
    let server = MockServer::start().await;
    let base = server.uri();
    Mock::given(method("POST"))
        .and(path("/wiki/rest/pat/latest/tokens"))
        .and(header("cookie", "JSESSIONID=s"))
        .and(header("x-atlassian-token", "no-check"))
        .and(body_json(json!({"name": "Tachyon to API (PC)"})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": 77, "name": "n", "expiringAt": "9999-12-31", "rawToken": "secret"})))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/bitbucket/rest/access-tokens/latest/users/alice_example.com"))
        .and(body_json(json!({"name": "n", "permissions": ["PROJECT_ADMIN", "REPO_ADMIN"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "123456", "token": "bb-secret"})))
        .mount(&server)
        .await;
    Mock::given(method("DELETE")).and(path("/wiki/rest/pat/latest/tokens/76")).respond_with(ResponseTemplate::new(204)).mount(&server).await;
    Mock::given(method("DELETE")).and(path("/jira/rest/pat/latest/tokens/5")).respond_with(ResponseTemplate::new(404)).mount(&server).await;
    Mock::given(method("POST")).and(path("/jira/rest/pat/latest/tokens")).respond_with(ResponseTemplate::new(403).set_body_json(json!({"message": "websudo"}))).mount(&server).await;

    let wiki = format!("{base}/wiki");
    let created = create_token(Service::Confluence, &wiki, "JSESSIONID=s", None, "Tachyon to API (PC)").await.unwrap();
    assert_eq!(created, Created { token: "secret".into(), id: "77".into() });
    let created = create_token(Service::Bitbucket, &format!("{base}/bitbucket"), "c", Some("alice_example.com"), "n").await.unwrap();
    assert_eq!(created, Created { token: "bb-secret".into(), id: "123456".into() });
    let refused = create_token(Service::Jira, &format!("{base}/jira"), "c", None, "n").await.unwrap_err();
    assert_eq!(refused.to_string(), "Jira refused to create a token (403) (websudo)");
    assert!(create_token(Service::Bitbucket, &format!("{base}/bitbucket"), "c", None, "n").await.is_err());
    revoke_token(Service::Confluence, &wiki, "c", None, "76").await.unwrap();
    revoke_token(Service::Jira, &format!("{base}/jira"), "c", None, "5").await.unwrap(); // gone already
}

#[tokio::test]
async fn backlog_keys_come_from_the_web_page_and_replace_the_older_ones() {
    let server = MockServer::start().await;
    let base = server.uri();
    let page = r#"<form><input type="hidden" value="csrf123" name="csrf-token"></form>"#;
    Mock::given(method("GET")).and(path("/EditApiSettings.action")).and(header("cookie", "s=1"))
        .respond_with(ResponseTemplate::new(200).set_body_string(page))
        .mount(&server).await;
    Mock::given(method("POST")).and(path("/r/personal-settings/api-keys.json")).and(header("x-csrf-token", "csrf123"))
        .and(header("x-requested-with", "XMLHttpRequest")).and(body_string("memo=Tachyon+to+API+%28PC%29"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": 3, "apiKey": "new", "memo": "Tachyon to API (PC)", "state": 0})))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/r/personal-settings/api-keys.json")).and(header("cookie", "s=1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"id": 1, "memo": "test"},
            {"id": 2, "memo": "Tachyon to API (PC)"},
            {"id": 3, "memo": "Tachyon to API (PC)"}
        ])))
        .mount(&server).await;
    for (id, times) in [(1, 0), (2, 1), (3, 0)] {
        Mock::given(method("DELETE")).and(path(format!("/r/personal-settings/api-keys/{id}.json"))).and(header("x-csrf-token", "csrf123"))
            .respond_with(ResponseTemplate::new(200)).expect(times)
            .mount(&server).await;
    }
    // Without a login; a page that is gone is an error, not "not logged in yet".
    Mock::given(method("GET")).and(path("/r/personal-settings/api-keys.json")).and(header("cookie", "out=1"))
        .respond_with(ResponseTemplate::new(401)).mount(&server).await;

    let who = |cookie: &'static str, url: String| async move { identity(Service::Backlog, &url, Auth::Cookie(cookie)).await };
    assert!(who("s=1", base.clone()).await.unwrap().is_some());
    assert_eq!(who("out=1", base.clone()).await.unwrap(), None);
    assert_eq!(who("s=1", format!("{base}/gone")).await.unwrap_err().to_string(), "Backlog answered 404");
    let created = create_token(Service::Backlog, &base, "s=1", None, "Tachyon to API (PC)").await.unwrap();
    assert_eq!(created, Created { token: "new".into(), id: "3".into() });
    revoke_older(Service::Backlog, &base, "s=1", None, "", &created, "Tachyon to API (PC)").await;
    assert_eq!(csrf_token(r#"<input name="csrf-token" value="a"><input name="token" value="b">"#).as_deref(), Some("a"));
    assert_eq!(csrf_token("<html></html>"), None);
}

#[test]
fn names_fit_atlassian_limits() {
    assert!(token_name().starts_with("Tachyon to API"));
    assert!(token_name().chars().count() <= MAX_NAME);
}

/// A Confluence that creates token 8 ("new") and knows the user of the token `works`.
async fn confluence(works: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path("/rest/pat/latest/tokens"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": 8, "rawToken": "new"})))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/rest/api/user/current")).and(header("authorization", format!("Bearer {works}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"type": "known", "displayName": "Alice"})))
        .with_priority(1).mount(&server).await;
    Mock::given(method("GET")).and(path("/rest/api/user/current"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"type": "anonymous"})))
        .mount(&server).await;
    server
}

fn revoked(id: u32, times: u64) -> Mock {
    Mock::given(method("DELETE")).and(path(format!("/rest/pat/latest/tokens/{id}"))).respond_with(ResponseTemplate::new(204)).expect(times)
}

#[tokio::test]
async fn a_new_token_replaces_the_old_one_once_it_works() {
    let server = confluence("new").await;
    revoked(7, 1).mount(&server).await;
    revoked(8, 0).mount(&server).await;
    let (created, user) = working_token(Service::Confluence, &server.uri(), "s=1", None, "n").await.unwrap();
    assert_eq!((created.id.as_str(), user.name.as_str()), ("8", "Alice"));
    revoke_older(Service::Confluence, &server.uri(), "s=1", None, "7", &created, "n").await;
    // Nothing to revoke: no token before, or this one.
    revoke_older(Service::Confluence, &server.uri(), "s=1", None, "", &created, "n").await;
    revoke_older(Service::Confluence, &server.uri(), "s=1", None, "8", &created, "n").await;
}

#[tokio::test]
async fn a_new_token_that_does_not_work_is_a_failure_and_is_revoked() {
    let server = confluence("another").await;
    revoked(7, 0).mount(&server).await;
    revoked(8, 1).mount(&server).await;
    let failure = working_token(Service::Confluence, &server.uri(), "s=1", None, "n").await.unwrap_err();
    assert_eq!(failure.to_string(), "Confluence created a token but does not accept it");
}

#[tokio::test]
async fn refusals_say_why() {
    let cases = [
        (Service::Confluence, "POST", "/rest/pat/latest/tokens", 400, json!({"exception": "java.lang.IllegalArgumentException", "error": "too many tokens"}), "Confluence refused to create a token (400) (too many tokens)"),
        (Service::Jira, "POST", "/rest/pat/latest/tokens", 401, json!({"message": "Client must be authenticated", "status-code": 401}), "Jira refused to create a token (401) (Client must be authenticated)"),
        (Service::Bitbucket, "PUT", "/rest/access-tokens/latest/users/me", 400, json!({"errors": [{"message": "not a valid permission"}]}), "Bitbucket refused to create a token (400) (not a valid permission)"),
        (Service::Backlog, "POST", "/r/personal-settings/api-keys.json", 400, json!({"errors": [{"message": "too many keys"}]}), "Backlog refused to create an API key (400) (too many keys)"),
        // An answer without the token, or that is no JSON at all (a login page).
        (Service::Confluence, "POST", "/rest/pat/latest/tokens", 200, json!({"id": 1}), "Confluence created a token but did not return it"),
        (Service::Jira, "POST", "/rest/pat/latest/tokens", 302, json!(null), "Jira refused to create a token (302)"),
        (Service::Backlog, "POST", "/r/personal-settings/api-keys.json", 200, json!({"id": 1}), "Backlog created a token but did not return it"),
    ];
    for (service, verb, at, status, body, said) in cases {
        let server = MockServer::start().await;
        Mock::given(method(verb)).and(path(at)).respond_with(ResponseTemplate::new(status).set_body_json(body)).mount(&server).await;
        Mock::given(method("GET")).and(path("/EditApiSettings.action"))
            .respond_with(ResponseTemplate::new(200).set_body_string(r#"<input name="csrf-token" value="c">"#)).mount(&server).await;
        let refused = working_token(service, &server.uri(), "s=1", Some("me"), "n").await.unwrap_err();
        assert_eq!(refused.to_string(), said);
    }
}

#[tokio::test]
async fn atlassian_pages_show_who_is_logged_in() {
    use crate::knowledge::signed_in;
    for (user, html, known) in [
        (Some("alice%40example.com"), "", true),
        (None, r#"<a data-username="alice@example.com">"#, true),
        (Some("anonymous"), r#"<a data-username="">"#, false),
        (None, "<form>", false),
    ] {
        let server = MockServer::start().await;
        let mut page = ResponseTemplate::new(200).set_body_string(html);
        if let Some(user) = user {
            page = page.insert_header("X-AUSERNAME", user);
        }
        Mock::given(method("GET")).and(header("cookie", "s=1")).respond_with(page).mount(&server).await;
        for service in [Service::Confluence, Service::Jira, Service::Bitbucket] {
            assert_eq!(signed_in(service, &server.uri(), "s=1").await, known, "{service:?} {user:?} {html}");
        }
    }
}
