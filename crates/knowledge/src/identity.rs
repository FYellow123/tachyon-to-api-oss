//! Who a token or login session belongs to on each service, and checking a service's token.

use serde_json::Value;

use super::tokens::BACKLOG_KEYS;
use super::{encode, failed, request, Auth, Service};
use app_shared::knowledge as config;
use crate::net::ThroughProxy;
use crate::problem::Problem;

/// The user a token or session belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct Identity {
    /// For people, e.g. "Alice Example".
    pub name: String,
    /// Bitbucket's user slug (its token requests need it); None elsewhere.
    pub slug: Option<String>,
}

/// What checking a token found.
#[derive(Debug, Clone, PartialEq)]
pub enum Check {
    Connected(Identity),
    /// The server took the request as anonymous: the token is wrong, revoked or expired.
    Invalid,
    /// The server could not be asked (network, proxy, server error).
    Unreachable(Problem),
}

/// Who `auth` is on `service` at `url` (None: anonymous).
pub async fn identity(service: Service, url: &str, auth: Auth<'_>) -> Result<Option<Identity>, Problem> {
    let get = |path: &str| request(service, reqwest::Method::GET, &format!("{url}{path}"), auth).header("Accept", "application/json");
    let failed = |e: reqwest::Error| failed(service, e);
    match service {
        Service::Confluence => {
            let response = get("/rest/api/user/current").send_through_proxy().await.map_err(failed)?;
            let status = response.status().as_u16();
            if status == 401 || status == 403 || response.status().is_redirection() {
                return Ok(None);
            }
            let body: Value = json_of(service, response).await?;
            Ok((body["type"] == "known").then(|| Identity { name: name_of(&body, &["displayName", "username"]), slug: None }))
        }
        Service::Jira => {
            let response = get("/rest/api/2/myself").send_through_proxy().await.map_err(failed)?;
            let status = response.status().as_u16();
            if status == 401 || status == 403 || response.status().is_redirection() {
                return Ok(None);
            }
            let body: Value = json_of(service, response).await?;
            Ok(Some(Identity { name: name_of(&body, &["displayName", "name"]), slug: None }))
        }
        Service::Bitbucket => {
            let response = get("/rest/api/1.0/application-properties").send_through_proxy().await.map_err(failed)?;
            if !response.status().is_success() {
                return Err(Problem::new("knowledge.answered").arg("service", "Bitbucket").arg("status", response.status().as_u16()));
            }
            // URL-encoded: "alice%40example.com" (2026-11-05).
            let user = response.headers().get("x-ausername").and_then(|v| v.to_str().ok());
            let Some(user) = user.map(|u| percent_encoding::percent_decode_str(u).decode_utf8_lossy().to_string()) else {
                return Ok(None);
            };
            // The slug and display name; the user name alone if the lookup fails.
            let lookup = get(&format!("/rest/api/1.0/users?filter={}&limit=25", encode(&user))).send_through_proxy().await;
            let found = match lookup {
                Ok(r) if r.status().is_success() => r.json::<Value>().await.ok().and_then(|body| {
                    body["values"].as_array()?.iter().find(|u| u["name"].as_str() == Some(user.as_str())).cloned()
                }),
                _ => None,
            };
            Ok(Some(match found {
                Some(u) => Identity { name: name_of(&u, &["displayName", "name"]), slug: u["slug"].as_str().map(str::to_string) },
                None => Identity { name: user.clone(), slug: None },
            }))
        }
        // The API takes no cookies: a session shows itself on the page that lists the API keys.
        Service::Backlog if matches!(auth, Auth::Cookie(_)) => {
            let response = get(BACKLOG_KEYS).header("X-Requested-With", "XMLHttpRequest").send_through_proxy().await.map_err(failed)?;
            if response.status().as_u16() == 401 || response.status().is_redirection() {
                return Ok(None);
            }
            // Anything else that is not the list is an error: Backlog may have changed its page.
            let body: Value = json_of(service, response).await?;
            Ok(body.is_array().then(|| Identity { name: String::new(), slug: None }))
        }
        Service::Backlog => {
            let response = get("/api/v2/users/myself").send_through_proxy().await.map_err(failed)?;
            if response.status().as_u16() == 401 {
                return Ok(None);
            }
            let body: Value = json_of(service, response).await?;
            Ok(Some(Identity { name: name_of(&body, &["name", "userId"]), slug: None }))
        }
    }
}

/// Whether Confluence, Jira or Bitbucket shows its own pages to a session as a logged-in user's:
/// asked when its API says that nobody is logged in. Measured in Chrome on 2026-12-23: these pages
/// answer with `X-AUSERNAME` (Jira: "anonymous" without a login) and have `data-username`.
pub async fn signed_in(service: Service, url: &str, cookie: &str) -> bool {
    let page = match service {
        // Its login page sends a logged-in user on to this one.
        Service::Bitbucket => "/dashboard",
        _ => service.login_path(),
    };
    let request = request(service, reqwest::Method::GET, &format!("{url}{page}"), Auth::Cookie(cookie)).header("Accept", "text/html");
    let Ok(response) = request.send_through_proxy().await else { return false };
    let named = response.headers().get("x-ausername").and_then(|v| v.to_str().ok()).is_some_and(|user| !user.is_empty() && user != "anonymous");
    named || response.text().await.is_ok_and(|html| html.split("data-username=\"").skip(1).any(|rest| !rest.starts_with('"')))
}

/// Check a service's token.
pub async fn check(service: Service, settings: &config::SourceSettings) -> Check {
    match identity(service, &settings.url, Auth::Token(&settings.token)).await {
        Ok(Some(identity)) => Check::Connected(identity),
        Ok(None) => Check::Invalid,
        Err(e) => Check::Unreachable(e),
    }
}

async fn json_of(service: Service, response: reqwest::Response) -> Result<Value, Problem> {
    let status = response.status();
    if !status.is_success() {
        return Err(Problem::new("knowledge.answered").arg("service", service.label()).arg("status", status.as_u16()));
    }
    // Without the URL: Backlog's carries the API key.
    response.json().await.map_err(|e| Problem::new("knowledge.unexpected").arg("service", service.label()).because_chain(&e.without_url()))
}

fn name_of(record: &Value, keys: &[&str]) -> String {
    keys.iter().find_map(|k| record[*k].as_str().filter(|s| !s.is_empty())).unwrap_or_default().to_string()
}
