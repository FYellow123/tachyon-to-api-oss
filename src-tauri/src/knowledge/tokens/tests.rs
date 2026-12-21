use super::*;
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
    Mock::given(method("POST")).and(path("/GenerateApiKey.action")).and(header("x-csrf-token", "csrf123"))
        .and(header("x-requested-with", "XMLHttpRequest")).and(body_string("memo=Tachyon+to+API+%28PC%29"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"apiKey": "new", "memo": "Tachyon to API (PC)", "created": "2026-11-05"})))
        .mount(&server).await;
    Mock::given(method("GET")).and(path("/GetApiKeyList.action"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"apiKey": "mine", "memo": "test"},
            {"apiKey": "old", "memo": "Tachyon to API (PC)"},
            {"apiKey": "new", "memo": "Tachyon to API (PC)"}
        ])))
        .mount(&server).await;
    Mock::given(method("POST")).and(path("/DeleteApiKey.action")).and(body_string("apiKey=old"))
        .respond_with(ResponseTemplate::new(200)).expect(1)
        .mount(&server).await;

    let created = create_token(Service::Backlog, &base, "s=1", None, "Tachyon to API (PC)").await.unwrap();
    assert_eq!(created, Created { token: "new".into(), id: String::new() });
    assert_eq!(csrf_token(r#"<input name="csrf-token" value="a"><input name="token" value="b">"#).as_deref(), Some("a"));
    assert_eq!(csrf_token("<html></html>"), None);
}

#[test]
fn names_fit_atlassian_limits() {
    assert!(token_name().starts_with("Tachyon to API"));
    assert!(token_name().chars().count() <= MAX_NAME);
}
