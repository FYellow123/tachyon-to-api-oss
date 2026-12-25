//! The company's knowledge: Confluence, Jira and Bitbucket (Atlassian Data Center), Backlog
//! (backlog.rs), SharePoint (sharepoint.rs), the file server (smb.rs) and Teams (teams.rs). Checking a token,
//! searching and reading for the MCP server (mcp.rs), and the tokens the app creates after
//! the user logs in (tokens.rs). SharePoint has no token: the login session itself is used.
//!
//! An invalid token is no error to the Atlassian servers: they answer as to an anonymous user (an
//! empty search, 200). Only the identity requests tell (see `identity`). Backlog refuses it (401).
//! Backlog takes its API key as a query parameter: errors never carry URLs (`failed`).

mod backlog;
mod engine;
mod extract;
mod ffi;
mod identity;
mod library;
mod mcp;
mod originals;
mod read;
mod registry;
mod search;
mod sharepoint;
mod smb;
mod teams;
mod tokens;

use std::sync::OnceLock;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, COOKIE};
use app_shared::knowledge as config;
use app_shared::{net, problem};
pub use app_shared::knowledge::{KnowledgeCall, Linked, Service, Source, Talk};

pub use identity::{check, identity, signed_in, Check, Identity};
pub use engine::Engine;
pub use app_shared::knowledge::protocol::{Choice, Folders, Reply};
pub use library::Library;
pub use mcp::SERVER_NAME;
pub use originals::{Originals, Saved};
pub use read::{read, Asked};
pub use registry::McpRegistry;
pub use search::{search, SearchArgs};
pub use sharepoint::{Renew, SharePoint};
pub use smb::FileServer;
pub use teams::{ChatList, Teams};
pub use tokens::{discard, revoke_older, token_name, working_token};

pub type Report<'a> = &'a (dyn Fn(Source, Talk) + Sync);

/// Talking to one system: reported when created, and its end when dropped: as failed, unless
/// `done` was called (an error, and a timeout that drops the whole tool call, both end it so).
struct Talking<'a> {
    source: Source,
    report: Report<'a>,
    done: bool,
}

impl<'a> Talking<'a> {
    fn start(source: impl Into<Source>, report: Report<'a>) -> Self {
        let source = source.into();
        report(source, Talk::Start);
        Self { source, report, done: false }
    }

    /// The system answered: the end is reported as Done.
    fn done(&mut self) {
        self.done = true;
    }
}

impl Drop for Talking<'_> {
    fn drop(&mut self) {
        (self.report)(self.source, if self.done { Talk::Done } else { Talk::Failed });
    }
}

/// How a request proves who it is: a token, or a login session's cookies (to create a token).
#[derive(Debug, Clone, Copy)]
pub enum Auth<'a> {
    Token(&'a str),
    Cookie(&'a str),
}

impl Auth<'_> {
    fn headers(self) -> HeaderMap {
        let mut headers = HeaderMap::new();
        let value = |text: String| HeaderValue::from_str(&text).ok();
        match self {
            Auth::Token(token) => {
                if let Some(v) = value(format!("Bearer {token}")) {
                    headers.insert(AUTHORIZATION, v);
                }
            }
            Auth::Cookie(cookie) => {
                if let Some(v) = value(cookie.to_string()) {
                    headers.insert(COOKIE, v);
                }
            }
        }
        headers
    }
}

/// A request to `service` with `auth`: Backlog wants its API key as the `apiKey` query parameter,
/// the others a Bearer header.
pub(crate) fn request(service: Service, method: reqwest::Method, url: &str, auth: Auth<'_>) -> reqwest::RequestBuilder {
    let client = match auth {
        Auth::Cookie(_) => login_http(),
        Auth::Token(_) => http(),
    };
    let builder = client.request(method, url);
    match (service, auth) {
        (Service::Backlog, Auth::Token(key)) => builder.query(&[("apiKey", key)]),
        _ => builder.headers(auth.headers()),
    }
}

/// A connection error without its URL (a Backlog URL carries the API key).
/// For the model: `.to_string()`, its English.
pub(crate) fn failed(service: Service, error: reqwest::Error) -> crate::problem::Problem {
    crate::problem::Problem::new("knowledge.unreachable").arg("service", service.label()).because_chain(&error.without_url())
}

/// One HTTP client for all these services: no redirects (a login page is no answer).
pub(crate) fn http() -> &'static reqwest::Client {
    static HTTP: OnceLock<reqwest::Client> = OnceLock::new();
    HTTP.get_or_init(|| client(Duration::from_secs(20)))
}

/// The one for the session of a login window. A server that does not answer at all (the company's,
/// from outside its network) is given up sooner: the window closes after three checks that failed
/// (engine/connect.rs). A slow answer is waited for as long as anywhere else.
pub(crate) fn login_http() -> &'static reqwest::Client {
    static HTTP: OnceLock<reqwest::Client> = OnceLock::new();
    HTTP.get_or_init(|| client(Duration::from_secs(5)))
}

fn client(connect_within: Duration) -> reqwest::Client {
    crate::net::client()
        .connect_timeout(connect_within)
        .timeout(Duration::from_secs(120))
        // Each test has a runtime of its own: a connection kept from another one is dead.
        .pool_max_idle_per_host(if cfg!(test) { 0 } else { usize::MAX })
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("HTTP client for the company search")
}

/// Percent-encode a query value or one path segment (RFC 3986 unreserved characters stay).
pub(crate) fn encode(text: &str) -> String {
    const SET: &percent_encoding::AsciiSet =
        &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');
    percent_encoding::utf8_percent_encode(text, SET).to_string()
}

/// The path has "." or ".." among its parts. An id from the model must not: the address it is put
/// into resolves them (encoded or not), and the request would go to another place on the server
/// with the user's token.
pub(crate) fn dotted(path: &str) -> bool {
    path.split('/').any(|part| part == "." || part == "..")
}

/// "/a b/c.txt" -> "a%20b/c.txt": each segment encoded, the slashes kept.
pub(crate) fn encode_path(path: &str) -> String {
    path.split('/').filter(|s| !s.is_empty()).map(encode).collect::<Vec<_>>().join("/")
}

/// The app the library works for: its name for people and its version.
#[derive(Debug, Clone, Copy)]
pub struct About {
    pub name: &'static str,
    pub version: &'static str,
}

static ABOUT: OnceLock<About> = OnceLock::new();

/// Say which app this is, before anything else (the first call counts).
pub fn set_about(about: About) {
    let _ = ABOUT.set(about);
}

pub(crate) fn about() -> About {
    *ABOUT.get_or_init(|| About { name: "Tachyon to API", version: env!("CARGO_PKG_VERSION") })
}

/// Where the user connects the systems and switches them, for the model to tell.
pub(crate) fn connections_page() -> String {
    format!("on the Connections page of {}", about().name)
}

#[cfg(test)]
pub(crate) mod test_support {
    use app_shared::knowledge::SourceSettings;

    pub fn service(url: &str, token: &str) -> SourceSettings {
        SourceSettings { url: url.into(), token: token.into(), token_id: String::new() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use identity::Identity;
    use test_support::service;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn checks_tell_connected_from_anonymous() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/wiki/rest/api/user/current"))
            .and(header("authorization", "Bearer good"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"type": "known", "displayName": "山田"})))
            .mount(&server)
            .await;
        // A wrong token is taken as anonymous, not refused.
        Mock::given(method("GET"))
            .and(path("/wiki/rest/api/user/current"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"type": "anonymous"})))
            .mount(&server)
            .await;
        Mock::given(method("GET")).and(path("/jira/rest/api/2/myself")).respond_with(ResponseTemplate::new(401)).mount(&server).await;
        Mock::given(method("GET"))
            .and(path("/bitbucket/rest/api/1.0/application-properties"))
            .and(header("authorization", "Bearer good"))
            .respond_with(ResponseTemplate::new(200).insert_header("X-AUSERNAME", "alice%40example.com").set_body_json(serde_json::json!({})))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/bitbucket/rest/api/1.0/users"))
            .and(query_param("filter", "alice@example.com"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "values": [{"name": "alice@example.com", "slug": "alice_example.com", "displayName": "Alice"}]
            })))
            .mount(&server)
            .await;

        let base = server.uri();
        let confluence = |token| service(&format!("{base}/wiki"), token);
        let expected = Identity { name: "山田".into(), slug: None };
        assert_eq!(check(Service::Confluence, &confluence("good")).await, Check::Connected(expected));
        assert_eq!(check(Service::Confluence, &confluence("bad")).await, Check::Invalid);
        assert_eq!(check(Service::Jira, &service(&format!("{base}/jira"), "bad")).await, Check::Invalid);
        let bitbucket = check(Service::Bitbucket, &service(&format!("{base}/bitbucket"), "good")).await;
        assert_eq!(bitbucket, Check::Connected(Identity { name: "Alice".into(), slug: Some("alice_example.com".into()) }));
        assert!(matches!(check(Service::Jira, &service("http://127.0.0.1:9/jira", "x")).await, Check::Unreachable(_)));
    }

    #[test]
    fn paths_are_encoded_by_segment() {
        assert_eq!(encode_path("/docs/設計 書/a+b.md"), "docs/%E8%A8%AD%E8%A8%88%20%E6%9B%B8/a%2Bb.md");
        assert_eq!(Source::from_id(" Jira "), Some(Service::Jira.into()));
        assert_eq!(Source::from_id("SMB"), Some(Source::Smb));
        assert_eq!(Source::from_id("sharepoint"), Some(Source::SharePoint));
        assert_eq!(serde_json::to_string(&[Source::Smb, Service::Jira.into()]).unwrap(), r#"["smb","jira"]"#);
        // The window names what to connect by these ids.
        let linked: Vec<Linked> = serde_json::from_str(r#"["sharepoint","jira"]"#).unwrap();
        assert_eq!(linked, [Linked::SharePoint, Service::Jira.into()]);
        assert_eq!(serde_json::to_string(&linked).unwrap(), r#"["sharepoint","jira"]"#);
        assert!(serde_json::from_str::<Vec<Linked>>(r#"["smb"]"#).is_err());
    }
}
