//! The company's knowledge: Confluence, Jira and Bitbucket (Atlassian Data Center), Backlog
//! (backlog.rs), SharePoint (sharepoint.rs), the file server (smb.rs) and Teams (teams.rs). Checking a token,
//! searching and reading for the MCP server (server/mcp.rs), and the tokens the app creates after
//! the user logs in (tokens.rs). SharePoint has no token: the login session itself is used.
//!
//! An invalid token is no error to the Atlassian servers: they answer as to an anonymous user (an
//! empty search, 200). Only the identity requests tell (see `identity`). Backlog refuses it (401).
//! Backlog takes its API key as a query parameter: errors never carry URLs (`failed`).

mod backlog;
mod extract;
mod identity;
mod originals;
mod read;
mod search;
mod sharepoint;
mod smb;
mod teams;
mod tokens;

use std::sync::OnceLock;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, COOKIE};
use serde::{Deserialize, Serialize};

use crate::config;

pub use identity::{check, identity, signed_in, Check, Identity};
pub use originals::{clear as clear_originals, Originals, Saved};
pub use read::{read, Asked};
pub use search::{search, SearchArgs};
pub use sharepoint::{Renew, SharePoint};
pub use smb::FileServer;
pub use teams::{ChatList, Choice, Teams};
pub use tokens::{discard, revoke_older, token_name, working_token};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Service {
    Confluence,
    Jira,
    Bitbucket,
    Backlog,
}

impl Service {
    pub fn id(self) -> &'static str {
        match self {
            Service::Confluence => "confluence",
            Service::Jira => "jira",
            Service::Bitbucket => "bitbucket",
            Service::Backlog => "backlog",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Service::Confluence => "Confluence",
            Service::Jira => "Jira",
            Service::Bitbucket => "Bitbucket",
            Service::Backlog => "Backlog",
        }
    }

    pub fn settings(self, cfg: &config::Knowledge) -> &config::SourceSettings {
        match self {
            Service::Confluence => &cfg.confluence,
            Service::Jira => &cfg.jira,
            Service::Bitbucket => &cfg.bitbucket,
            Service::Backlog => &cfg.backlog,
        }
    }

    pub fn settings_mut(self, cfg: &mut config::Knowledge) -> &mut config::SourceSettings {
        match self {
            Service::Confluence => &mut cfg.confluence,
            Service::Jira => &mut cfg.jira,
            Service::Bitbucket => &mut cfg.bitbucket,
            Service::Backlog => &mut cfg.backlog,
        }
    }

    /// The login page, relative to the service's url (Backlog sends a logged-out user from its
    /// dashboard to its login page, and back).
    pub fn login_path(self) -> &'static str {
        match self {
            Service::Confluence => "/login.action",
            Service::Jira => "/login.jsp",
            Service::Bitbucket => "/login",
            Service::Backlog => "/dashboard",
        }
    }
}

/// What the user connects by logging in, with a state of its own in the window (status::Link): a
/// service (the app then keeps a token) or SharePoint (the app keeps the login session).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Linked {
    Service(Service),
    SharePoint,
}

impl Linked {
    pub const ALL: [Linked; 5] = [
        Linked::Service(Service::Confluence),
        Linked::Service(Service::Jira),
        Linked::Service(Service::Bitbucket),
        Linked::Service(Service::Backlog),
        Linked::SharePoint,
    ];

    pub fn id(self) -> &'static str {
        Source::from(self).id()
    }

    pub fn label(self) -> &'static str {
        Source::from(self).label()
    }

    /// The user connected it: there is a token, or SharePoint's login was made.
    pub fn connected(self, cfg: &config::Knowledge) -> bool {
        match self {
            Linked::Service(service) => !service.settings(cfg).token.is_empty(),
            Linked::SharePoint => cfg.sharepoint.connected,
        }
    }

    /// Where it is served.
    pub fn url(self, cfg: &config::Knowledge) -> &str {
        match self {
            Linked::Service(service) => &service.settings(cfg).url,
            Linked::SharePoint => &cfg.sharepoint.url,
        }
    }

    /// The page its login window opens, relative to its url.
    pub fn login_path(self) -> &'static str {
        match self {
            Linked::Service(service) => service.login_path(),
            Linked::SharePoint => sharepoint::LOGIN_PATH,
        }
    }
}

impl From<Service> for Linked {
    fn from(service: Service) -> Self {
        Linked::Service(service)
    }
}

impl From<Linked> for Source {
    fn from(linked: Linked) -> Self {
        match linked {
            Linked::Service(service) => Source::Service(service),
            Linked::SharePoint => Source::SharePoint,
        }
    }
}

/// As its id: "jira", "sharepoint".
impl Serialize for Linked {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for Linked {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Linked::ALL.into_iter().find(|l| l.id() == id).ok_or_else(|| serde::de::Error::custom(format!("unknown system {id:?}")))
    }
}

/// What a search asks and a read reads from: one of the services with a token, SharePoint (the
/// login session), the file server (which takes the user's own account: no token, no login), or the
/// messages the Teams app keeps on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Service(Service),
    SharePoint,
    Smb,
    Teams,
}

impl Source {
    pub const ALL: [Source; 7] = [
        Source::Service(Service::Confluence),
        Source::Service(Service::Jira),
        Source::Service(Service::Bitbucket),
        Source::Service(Service::Backlog),
        Source::SharePoint,
        Source::Smb,
        Source::Teams,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Source::Service(service) => service.id(),
            Source::SharePoint => "sharepoint",
            Source::Smb => "smb",
            Source::Teams => "teams",
        }
    }

    pub fn from_id(id: &str) -> Option<Source> {
        Source::ALL.into_iter().find(|s| s.id() == id.trim().to_ascii_lowercase())
    }

    pub fn label(self) -> &'static str {
        match self {
            Source::Service(service) => service.label(),
            Source::SharePoint => "SharePoint",
            Source::Smb => "File server",
            Source::Teams => "Teams",
        }
    }
}

impl From<Service> for Source {
    fn from(service: Service) -> Self {
        Source::Service(service)
    }
}

/// As its id: "jira", "smb".
impl Serialize for Source {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

/// What a search or read tells about one system it talks to (server/mcp.rs): the window runs a dot
/// to the system and back, and a failure gets the system checked again (a revoked token often
/// looks like something else: Atlassian takes it as anonymous, and reading then finds nothing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Talk {
    Start,
    Done,
    /// Done with an error, or given up.
    Failed,
}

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
    let builder = http().request(method, url);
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
    HTTP.get_or_init(|| {
        crate::net::client()
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(120))
            // Each test has a runtime of its own: a connection kept from another one is dead.
            .pool_max_idle_per_host(if cfg!(test) { 0 } else { usize::MAX })
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("HTTP client for the company search")
    })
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

#[cfg(test)]
pub(crate) mod test_support {
    use crate::config::SourceSettings;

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
