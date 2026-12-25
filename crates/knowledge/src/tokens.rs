//! Tokens the app creates with a login session's cookies (the "connect" button), and revokes
//! when it creates the next one. Measured in Chrome on 2026-11-05 (create, use, revoke):
//! - Confluence / Jira: POST {url}/rest/pat/latest/tokens {"name"} -> 201 {id, rawToken}; no
//!   expiry given = never expires (expiringAt is year 9999); DELETE …/tokens/{id} -> 204.
//! - Bitbucket: PUT {url}/rest/access-tokens/latest/users/{slug} {"name", "permissions"} -> 200
//!   {id, token}; no expiryDays = never expires; DELETE …/users/{slug}/{id} -> 204. The app asks
//!   for admin permissions on projects and repositories (the user's choice, 2026-11-05: read-only
//!   at first); Bitbucket gives no more than the user has.
//! - Backlog (its API takes no cookies; these are the web page's own endpoints, measured in Chrome
//!   on 2026-12-23, when the older /GetApiKeyList.action and its siblings answered 404): the CSRF
//!   token is the `csrf-token` input of /EditApiSettings.action, sent as `X-CSRF-Token` with
//!   `X-Requested-With: XMLHttpRequest`; POST BACKLOG_KEYS (form `memo`) -> {id, apiKey, memo,
//!   displayHint, state, revoked, created}, the only time the key is given; GET BACKLOG_KEYS -> the
//!   same without `apiKey`, 401 without a login; DELETE /r/personal-settings/api-keys/{id}.json.
//!   The app's key is the one whose memo is `token_name()`: older ones with that memo are deleted
//!   when a new one is made (also those made before the keys had an id). It does not mind a wrong
//!   CSRF token (2026-12-23: a key was made all the same).
//! - Why a token was refused (2026-12-23): Confluence / Jira 400 {exception, error: "…"}, 401
//!   {message}; Bitbucket and Backlog {errors: [{message}]}.
//!
//! Never logs a token.

use std::time::Duration;

use crate::net::ThroughProxy;
use serde_json::{json, Value};

use super::{check, encode, failed, http, Auth, Check, Identity, Service};
use app_shared::knowledge::SourceSettings;
use crate::problem::Problem;

/// The login window waits for each of these steps no longer than this.
const STEP: Duration = Duration::from_secs(30);
/// How often a new token is tried before it counts as not working, and the pause in between.
const TRIES: u32 = 3;
const TRY_AGAIN: Duration = if cfg!(test) { Duration::from_millis(5) } else { Duration::from_secs(2) };

/// Confluence and Jira refuse longer names.
const MAX_NAME: usize = 40;
/// The user's API keys, as Backlog's own settings page lists and creates them.
pub(super) const BACKLOG_KEYS: &str = "/r/personal-settings/api-keys.json";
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

/// Create a token and make sure that the service takes it: the token, and who it belongs to. One
/// that does not work is revoked again; the tokens there were before are left alone either way.
pub async fn working_token(service: Service, url: &str, cookie: &str, slug: Option<&str>, name: &str) -> Result<(Created, Identity), Problem> {
    let slow = |_| Problem::new("tokens.slow").arg("service", service.label());
    let created = tokio::time::timeout(STEP, create_token(service, url, cookie, slug, name)).await.map_err(slow)??;
    let settings = SourceSettings { url: url.to_string(), token: created.token.clone(), token_id: created.id.clone() };
    match tokio::time::timeout(STEP, try_token(service, &settings)).await.map_err(slow).flatten() {
        Ok(identity) => Ok((created, identity)),
        Err(e) => {
            discard(service, url, cookie, slug, &created).await;
            Err(e)
        }
    }
}

/// Who a new token belongs to.
async fn try_token(service: Service, settings: &SourceSettings) -> Result<Identity, Problem> {
    let mut tried = 0;
    loop {
        let problem = match check(service, settings).await {
            Check::Connected(identity) => return Ok(identity),
            Check::Invalid => Problem::new("tokens.not_accepted").arg("service", service.label()),
            Check::Unreachable(e) => e,
        };
        tried += 1;
        if tried == TRIES {
            return Err(problem);
        }
        tokio::time::sleep(TRY_AGAIN).await;
    }
}

/// Revoke a new token that is not going to be used.
pub async fn discard(service: Service, url: &str, cookie: &str, slug: Option<&str>, created: &Created) {
    if created.id.is_empty() {
        log::warn!("the new {} token is not used and stays: it came without an id", service.label());
        return;
    }
    match tokio::time::timeout(STEP, revoke_token(service, url, cookie, slug, &created.id)).await {
        Ok(Ok(())) => log::info!("revoked the new {} token: it is not used", service.label()),
        Ok(Err(e)) => log::warn!("{e}"),
        Err(_) => log::warn!("{} did not answer when the new token was to be revoked", service.label()),
    }
}

/// Revoke what `new` replaces: the token the app created before (`old`: its id, may be empty), on
/// Backlog every key of the app's on this computer.
pub async fn revoke_older(service: Service, url: &str, cookie: &str, slug: Option<&str>, old: &str, new: &Created, name: &str) {
    let revoke = async {
        if service == Service::Backlog {
            return backlog_delete_older(url, cookie, &new.id, name).await;
        }
        if old.is_empty() || old == new.id {
            return Ok(());
        }
        revoke_token(service, url, cookie, slug, old).await?;
        log::info!("revoked the {} token the app created before", service.label());
        Ok(())
    };
    match tokio::time::timeout(STEP, revoke).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => log::warn!("{e}"),
        Err(_) => log::warn!("{} did not answer when the older token was to be revoked", service.label()),
    }
}

/// What a refusal says, in the user's language on that service (empty: nothing).
fn reason(body: &Value) -> &str {
    body["message"].as_str().or(body["errors"][0]["message"].as_str()).or(body["error"].as_str()).unwrap_or_default().trim()
}

fn because_of(refused: Problem, body: &Value) -> Problem {
    match reason(body) {
        "" => refused,
        reason => refused.because(reason),
    }
}

/// Create a never-expiring token; `slug`: Bitbucket's user slug.
async fn create_token(service: Service, url: &str, cookie: &str, slug: Option<&str>, name: &str) -> Result<Created, Problem> {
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
        return Err(because_of(Problem::new("tokens.refused").arg("service", service.label()).arg("status", status.as_u16()), &body));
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
async fn revoke_token(service: Service, url: &str, cookie: &str, slug: Option<&str>, id: &str) -> Result<(), Problem> {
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
    let response = backlog_page(reqwest::Method::POST, &format!("{url}{BACKLOG_KEYS}"), url, cookie)
        .header("X-CSRF-Token", &csrf)
        .form(&[("memo", name)])
        .send_through_proxy()
        .await
        .map_err(|e| failed(Service::Backlog, e))?;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or_default();
    if !status.is_success() {
        return Err(because_of(Problem::new("tokens.backlog_refused").arg("status", status.as_u16()), &body));
    }
    match body["apiKey"].as_str() {
        Some(key) if !key.is_empty() => Ok(Created { token: key.to_string(), id: body["id"].as_u64().map(|id| id.to_string()).unwrap_or_default() }),
        _ => Err(Problem::new("tokens.not_returned").arg("service", Service::Backlog.label())),
    }
}

/// Delete the keys the app made on this computer before the one with the id `new`.
async fn backlog_delete_older(url: &str, cookie: &str, new: &str, name: &str) -> Result<(), Problem> {
    if new.is_empty() {
        return Ok(()); // It cannot be told from the older ones: all of them stay.
    }
    let listed = backlog_page(reqwest::Method::GET, &format!("{url}{BACKLOG_KEYS}"), url, cookie)
        .send_through_proxy()
        .await
        .map_err(|e| failed(Service::Backlog, e))?;
    let keys: Value = listed.json().await.unwrap_or_default();
    let older: Vec<String> = keys
        .as_array()
        .into_iter()
        .flatten()
        .filter(|k| k["memo"].as_str() == Some(name))
        .filter_map(|k| k["id"].as_u64())
        .map(|id| id.to_string())
        .filter(|id| id != new)
        .collect();
    if older.is_empty() {
        return Ok(());
    }
    let csrf = backlog_csrf(url, cookie).await?;
    let mut deleted = 0;
    for old in &older {
        match backlog_delete(url, cookie, &csrf, old).await {
            Ok(()) => deleted += 1,
            Err(e) => log::warn!("{e}"),
        }
    }
    if deleted > 0 {
        log::info!("deleted {deleted} older Backlog API key(s) of the app");
    }
    Ok(())
}

async fn backlog_delete(url: &str, cookie: &str, csrf: &str, id: &str) -> Result<(), Problem> {
    let endpoint = format!("{url}/r/personal-settings/api-keys/{}.json", encode(id));
    let response = backlog_page(reqwest::Method::DELETE, &endpoint, url, cookie)
        .header("X-CSRF-Token", csrf)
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
