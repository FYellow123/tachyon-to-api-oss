//! Tokens the app creates with a login session's cookies (the "connect" button), and revokes
//! when it creates the next one. Measured in Chrome on 2026-11-05 (create, use, revoke):
//! - Confluence / Jira: POST {url}/rest/pat/latest/tokens {"name"} -> 201 {id, rawToken}; no
//!   expiry given = never expires (expiringAt is year 9999); DELETE …/tokens/{id} -> 204.
//! - Bitbucket: PUT {url}/rest/access-tokens/latest/users/{slug} {"name", "permissions"} -> 200
//!   {id, token}; no expiryDays = never expires; DELETE …/users/{slug}/{id} -> 204. The app asks
//!   for admin permissions on projects and repositories (the user's choice, 2026-11-05: read-only
//!   at first); Bitbucket gives no more than the user has.
//! - Backlog (its API takes no cookies; these are the web page's own endpoints, measured in Chrome
//!   on 2026-11-05): the CSRF token is the `csrf-token` input of /EditApiSettings.action, sent as
//!   `X-CSRF-Token` with `X-Requested-With: XMLHttpRequest`; POST /GenerateApiKey.action
//!   (form `memo`) -> 200 {apiKey, memo, created}; GET /GetApiKeyList.action -> [{apiKey, memo,
//!   created}]; POST /DeleteApiKey.action (form `apiKey`) -> 200. Keys never expire. The app's
//!   key is the one whose memo is `token_name()`: older ones with that memo are deleted when a new
//!   one is made (no id to keep).
//!
//! Never logs a token.

use crate::net::ThroughProxy;
use serde_json::{json, Value};

use super::{encode, failed, http, Auth, Service};
use crate::problem::Problem;

/// Confluence and Jira refuse longer names.
const MAX_NAME: usize = 40;
const BITBUCKET_PERMISSIONS: [&str; 2] = ["PROJECT_ADMIN", "REPO_ADMIN"];

/// A token the app created.
#[derive(Debug, Clone, PartialEq)]
pub struct Created {
    pub token: String,
    pub id: String,
}

/// "Tachyon to API (<computer>)", within MAX_NAME characters.
pub fn token_name() -> String {
    let named = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).ok().filter(|name| !name.trim().is_empty());
    let host = named.or_else(hostname).unwrap_or_default();
    let name = if host.trim().is_empty() { "Tachyon to API".to_string() } else { format!("Tachyon to API ({})", host.trim()) };
    name.chars().take(MAX_NAME).collect()
}

/// The computer's name as the system has it: a Mac's apps get no variable with it.
#[cfg(unix)]
fn hostname() -> Option<String> {
    let name = nix::unistd::gethostname().ok()?;
    Some(name.to_string_lossy().trim_end_matches(".local").to_string()).filter(|name| !name.is_empty())
}

#[cfg(not(unix))]
fn hostname() -> Option<String> {
    None
}

fn origin(url: &str) -> String {
    url::Url::parse(url).map(|u| u.origin().ascii_serialization()).unwrap_or_default()
}

/// A request with the session's cookies, as the web page would send it.
fn session(method: reqwest::Method, url: &str, base: &str, cookie: &str) -> reqwest::RequestBuilder {
    http()
        .request(method, url)
        .headers(Auth::Cookie(cookie).headers())
        .header("X-Atlassian-Token", "no-check")
        .header("Origin", origin(base))
        .header("Accept", "application/json")
}

/// Create a never-expiring token; `slug`: Bitbucket's user slug.
pub async fn create_token(service: Service, url: &str, cookie: &str, slug: Option<&str>, name: &str) -> Result<Created, Problem> {
    let request = match service {
        Service::Backlog => return backlog_create(url, cookie, name).await,
        Service::Confluence | Service::Jira => {
            session(reqwest::Method::POST, &format!("{url}/rest/pat/latest/tokens"), url, cookie).json(&json!({"name": name}))
        }
        Service::Bitbucket => {
            let slug = slug.ok_or_else(|| Problem::new("tokens.no_user"))?;
            let endpoint = format!("{url}/rest/access-tokens/latest/users/{}", encode(slug));
            session(reqwest::Method::PUT, &endpoint, url, cookie).json(&json!({"name": name, "permissions": BITBUCKET_PERMISSIONS}))
        }
    };
    let response = request.send_through_proxy().await.map_err(|e| failed(service, e))?;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or_default();
    if !status.is_success() {
        let message = body["message"].as_str().or(body["errors"][0]["message"].as_str()).unwrap_or_default();
        let refused = Problem::new("tokens.refused").arg("service", service.label()).arg("status", status.as_u16());
        return Err(if message.is_empty() { refused } else { refused.because(message) });
    }
    let token = match service {
        Service::Bitbucket => body["token"].as_str(),
        _ => body["rawToken"].as_str(),
    };
    let id = match &body["id"] {
        Value::String(id) => id.clone(),
        Value::Number(id) => id.to_string(),
        _ => String::new(),
    };
    match token {
        Some(token) if !token.is_empty() => Ok(Created { token: token.to_string(), id }),
        _ => Err(Problem::new("tokens.not_returned").arg("service", service.label())),
    }
}

/// Revoke a token the app created; one that is gone already counts as revoked.
pub async fn revoke_token(service: Service, url: &str, cookie: &str, slug: Option<&str>, id: &str) -> Result<(), Problem> {
    let endpoint = match service {
        Service::Backlog => {
            let csrf = backlog_csrf(url, cookie).await?;
            return backlog_delete(url, cookie, &csrf, id).await;
        }
        Service::Confluence | Service::Jira => format!("{url}/rest/pat/latest/tokens/{}", encode(id)),
        Service::Bitbucket => {
            let slug = slug.ok_or_else(|| Problem::new("tokens.no_user"))?;
            format!("{url}/rest/access-tokens/latest/users/{}/{}", encode(slug), encode(id))
        }
    };
    let response = session(reqwest::Method::DELETE, &endpoint, url, cookie).send_through_proxy().await.map_err(|e| failed(service, e))?;
    match response.status().as_u16() {
        200..=299 | 404 => Ok(()),
        status => Err(Problem::new("tokens.revoke_refused").arg("service", service.label()).arg("status", status)),
    }
}

/// A request of Backlog's own web page, with the session's cookies.
fn backlog_page(method: reqwest::Method, url: &str, base: &str, cookie: &str) -> reqwest::RequestBuilder {
    http()
        .request(method, url)
        .headers(Auth::Cookie(cookie).headers())
        .header("X-Requested-With", "XMLHttpRequest")
        .header("Origin", origin(base))
        .header("Accept", "application/json")
}

/// The CSRF token of the session (the `csrf-token` input of the API settings page).
async fn backlog_csrf(url: &str, cookie: &str) -> Result<String, Problem> {
    let page = backlog_page(reqwest::Method::GET, &format!("{url}/EditApiSettings.action"), url, cookie)
        .header("Accept", "text/html")
        .send_through_proxy()
        .await
        .map_err(|e| failed(Service::Backlog, e))?;
    if !page.status().is_success() {
        return Err(Problem::new("tokens.backlog_settings").arg("status", page.status().as_u16()));
    }
    let html = page.text().await.map_err(|e| failed(Service::Backlog, e))?;
    csrf_token(&html).ok_or_else(|| Problem::new("tokens.backlog_csrf"))
}

fn csrf_token(html: &str) -> Option<String> {
    let at = html.find("name=\"csrf-token\"")?;
    let start = html[..at].rfind('<')?;
    let end = at + html[at..].find('>')?;
    let value = html[start..end].split("value=\"").nth(1)?;
    Some(value[..value.find('"')?].to_string()).filter(|v| !v.is_empty())
}

async fn backlog_create(url: &str, cookie: &str, name: &str) -> Result<Created, Problem> {
    let csrf = backlog_csrf(url, cookie).await?;
    let response = backlog_page(reqwest::Method::POST, &format!("{url}/GenerateApiKey.action"), url, cookie)
        .header("X-CSRF-Token", &csrf)
        .form(&[("memo", name)])
        .send_through_proxy()
        .await
        .map_err(|e| failed(Service::Backlog, e))?;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or_default();
    let Some(key) = body["apiKey"].as_str().filter(|k| status.is_success() && !k.is_empty()).map(str::to_string) else {
        return Err(Problem::new("tokens.backlog_refused").arg("status", status.as_u16()));
    };
    // The keys the app made on this computer before: this one replaces them.
    let listed = backlog_page(reqwest::Method::GET, &format!("{url}/GetApiKeyList.action"), url, cookie).send_through_proxy().await;
    let keys = match listed {
        Ok(r) if r.status().is_success() => r.json::<Value>().await.unwrap_or_default(),
        _ => Value::Null,
    };
    let older: Vec<&str> = keys
        .as_array()
        .into_iter()
        .flatten()
        .filter(|k| k["memo"].as_str() == Some(name))
        .filter_map(|k| k["apiKey"].as_str())
        .filter(|k| *k != key)
        .collect();
    for old in &older {
        if let Err(e) = backlog_delete(url, cookie, &csrf, old).await {
            log::warn!("{e}");
        }
    }
    if !older.is_empty() {
        log::info!("deleted {} older Backlog API key(s) of the app", older.len());
    }
    Ok(Created { token: key, id: String::new() })
}

async fn backlog_delete(url: &str, cookie: &str, csrf: &str, key: &str) -> Result<(), Problem> {
    let response = backlog_page(reqwest::Method::POST, &format!("{url}/DeleteApiKey.action"), url, cookie)
        .header("X-CSRF-Token", csrf)
        .form(&[("apiKey", key)])
        .send_through_proxy()
        .await
        .map_err(|e| failed(Service::Backlog, e))?;
    match response.status().as_u16() {
        200..=299 | 404 => Ok(()),
        status => Err(Problem::new("tokens.backlog_delete").arg("status", status)),
    }
}

#[cfg(test)]
mod tests;
