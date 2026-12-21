//! SharePoint Online: the sites the user can see, and the OneDrive files its search finds,
//! searched with SharePoint's own search (search.rs) and read as text (read.rs, page.rs).
//!
//! A user cannot make a token for it. The requests carry the cookies of a login session instead:
//! taken from the app's login window (app/knowledge/sharepoint.rs) and kept in memory only. They
//! stop being accepted after some days; the app then logs in again in a hidden window (`Renew`),
//! which asks nothing of the user while the window's profile still knows the account.
//!
//! Measured on contoso.sharepoint.com (2026-11-20): a search takes about a second; the session
//! of the main address also reads OneDrive (`-my`), through the shares API and the download links
//! it gives; a request without a session is answered 403 with `X-Forms_Based_Auth_Required`. The
//! file API takes a session only from what calls itself a browser (see AGENT).

mod page;
mod read;
mod search;

use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use reqwest::header::{ACCEPT, COOKIE, USER_AGENT};
use serde_json::Value;

use super::identity::{Check, Identity};
use super::{encode, encode_path, http};
use crate::config;
use crate::net::ThroughProxy;
use crate::problem::Problem;

pub(super) use read::{parse_id, Target};

/// The page a login window opens: SharePoint's start page, which every user may see.
pub(super) const LOGIN_PATH: &str = "/_layouts/15/sharepoint.aspx";
/// After a renewal failed, the next one waits this long (each takes a hidden window and seconds).
const RENEW_AGAIN_AFTER: Duration = Duration::from_secs(10 * 60);
/// JSON without OData's metadata.
const JSON: &str = "application/json;odata=nometadata";
/// What the requests say they come from. The file API (`/_api/v2.0`: files, folders, sharing
/// links, OneDrive) takes a login session's cookies only from a browser, which it tells by this
/// start of the name: "Mozilla/5.0" alone is taken, every other name ("tachyon-to-api/1.2.1",
/// curl's, none at all) is answered 403 accessDenied (measured 2026-11-20). The search and the
/// sites' own API (`/_api/web`) take any name.
const AGENT: &str = concat!("Mozilla/5.0 (compatible; tachyon-to-api/", env!("CARGO_PKG_VERSION"), ")");

/// Logs in again without the user and gives the new session's cookies (the app's hidden window).
pub type Renew = Arc<dyn Fn() -> BoxFuture<'static, Result<String, String>> + Send + Sync>;

/// SharePoint's login session, and what is asked with it.
#[derive(Default)]
pub struct SharePoint {
    session: Mutex<Option<Session>>,
    renew: OnceLock<Renew>,
    /// One renewal at a time: the requests refused together wait for the same one.
    renewing: tokio::sync::Mutex<()>,
    /// When the last renewal failed (None: it worked, or there was none).
    renew_failed: Mutex<Option<Instant>>,
}

#[derive(Clone)]
struct Session {
    /// The address the cookies were made for.
    url: String,
    cookie: Arc<str>,
}

/// Why a request got no answer to work with.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Failure {
    /// The session is not accepted, and could not be renewed.
    Expired,
    /// SharePoint's own refusal: the status and what it says.
    Status(u16, String),
    Other(Problem),
}

impl Failure {
    /// There is no such thing (or the user may not see it, or it is not what was asked for).
    fn absent(&self) -> bool {
        matches!(self, Failure::Status(400 | 403 | 404, _))
    }
}

impl From<Failure> for Problem {
    fn from(failure: Failure) -> Problem {
        match failure {
            Failure::Expired => Problem::new("sharepoint.expired"),
            Failure::Status(403 | 404, _) => Problem::new("sharepoint.not_found"),
            Failure::Status(status, message) => {
                let answered = Problem::new("knowledge.answered").arg("service", "SharePoint").arg("status", status);
                if message.is_empty() { answered } else { answered.because(message) }
            }
            Failure::Other(e) => e,
        }
    }
}

/// For the model: its English.
impl From<Failure> for String {
    fn from(failure: Failure) -> String {
        Problem::from(failure).to_string()
    }
}

impl SharePoint {
    /// The cookies of a login at `url` that worked: used from now on.
    pub fn sign_in(&self, url: &str, cookie: String) {
        *self.renew_failed.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.session.lock().unwrap_or_else(|e| e.into_inner()) = Some(Session { url: url.to_string(), cookie: cookie.into() });
    }

    /// Forget the session (disconnected, logged out, or served elsewhere now).
    pub fn sign_out(&self) {
        *self.session.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.renew_failed.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// How a session that is refused (or missing) is made anew; set once, when the app starts.
    pub fn renew_with(&self, renew: Renew) {
        let _ = self.renew.set(renew);
    }

    fn cookie(&self, url: &str) -> Option<Arc<str>> {
        let session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        session.as_ref().filter(|s| s.url == url).map(|s| s.cookie.clone())
    }

    /// A session newer than `refused` (None: any): another request's renewal, or one made now.
    async fn renewed(&self, url: &str, refused: Option<&Arc<str>>) -> Result<Arc<str>, Failure> {
        let _one_at_a_time = self.renewing.lock().await;
        if let Some(cookie) = self.cookie(url)
            && refused.is_none_or(|old| !Arc::ptr_eq(old, &cookie))
        {
            return Ok(cookie);
        }
        let failed = *self.renew_failed.lock().unwrap_or_else(|e| e.into_inner());
        if failed.is_some_and(|at| at.elapsed() < RENEW_AGAIN_AFTER) {
            return Err(Failure::Expired);
        }
        let renew = self.renew.get().ok_or(Failure::Expired)?;
        match renew().await {
            Ok(cookie) => {
                log::info!("logged in to SharePoint again (hidden window)");
                self.sign_in(url, cookie);
                self.cookie(url).ok_or(Failure::Expired)
            }
            Err(e) => {
                log::info!("SharePoint's login could not be renewed without the user ({e})");
                *self.renew_failed.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
                Err(Failure::Expired)
            }
        }
    }

    /// Send what `request` builds with the session's cookies; a session that is refused is renewed
    /// once, and the request sent again.
    async fn send(&self, cfg: &config::SharePoint, request: impl Fn() -> reqwest::RequestBuilder) -> Result<reqwest::Response, Failure> {
        let mut cookie = match self.cookie(&cfg.url) {
            Some(cookie) => cookie,
            None => self.renewed(&cfg.url, None).await?,
        };
        for last in [false, true] {
            let request = request().header(COOKIE, &*cookie).header(USER_AGENT, AGENT);
            let response = request.send_through_proxy().await.map_err(|e| Failure::Other(unreached(e)))?;
            if !refused(&response) {
                return Ok(response);
            }
            if last {
                break;
            }
            cookie = self.renewed(&cfg.url, Some(&cookie)).await?;
        }
        Err(Failure::Expired)
    }

    /// GET `url` as JSON.
    async fn json(&self, cfg: &config::SharePoint, url: &str) -> Result<Value, Failure> {
        answer(url, self.send(cfg, || http().get(url).header(ACCEPT, JSON)).await?).await
    }

    /// The address of the site that `place` is in or is itself (a folder's or a file's place
    /// too): the one request the sites' API answers at any address under a site.
    async fn site_of(&self, cfg: &config::SharePoint, place: &Place) -> Result<String, Failure> {
        let url = format!("{}/_api/contextinfo", place.url());
        let info = answer(&url, self.send(cfg, || http().post(&url).header(ACCEPT, JSON).body("")).await?).await?;
        Ok(info["WebFullUrl"].as_str().unwrap_or(&place.host).trim_end_matches('/').to_string())
    }

    /// Whether the session is accepted (renewed first when it is not), and whose it is.
    pub async fn check(&self, cfg: &config::SharePoint) -> Check {
        match self.json(cfg, &who_url(&cfg.url)).await {
            Ok(user) => Check::Connected(Identity { name: user["Title"].as_str().unwrap_or_default().to_string(), slug: None }),
            Err(Failure::Expired) => Check::Invalid,
            Err(e) => Check::Unreachable(e.into()),
        }
    }

    /// Who the cookies of a login session belong to at `url` (None: nobody, they are not accepted):
    /// what a login window is asked while the user logs in.
    pub async fn identity(url: &str, cookie: &str) -> Result<Option<Identity>, Problem> {
        let request = http().get(who_url(url)).header(ACCEPT, JSON).header(COOKIE, cookie).header(USER_AGENT, AGENT);
        let response = request.send_through_proxy().await.map_err(unreached)?;
        if refused(&response) {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(Problem::new("knowledge.answered").arg("service", "SharePoint").arg("status", response.status().as_u16()));
        }
        let user: Value = response.json().await.map_err(|e| unexpected().because_chain(&e.without_url()))?;
        Ok(Some(Identity { name: user["Title"].as_str().unwrap_or_default().to_string(), slug: None }))
    }
}

/// An answer's JSON, or SharePoint's refusal.
async fn answer(url: &str, response: reqwest::Response) -> Result<Value, Failure> {
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        let said = message(&text);
        log::debug!("SharePoint answered {} for {}: {said}", status.as_u16(), url.split('?').next().unwrap_or(url));
        return Err(Failure::Status(status.as_u16(), said));
    }
    serde_json::from_str(&text).map_err(|e| Failure::Other(unexpected().because(e)))
}

fn who_url(url: &str) -> String {
    format!("{url}/_api/web/currentuser?$select=Title")
}

fn unreached(error: reqwest::Error) -> Problem {
    Problem::new("knowledge.unreachable").arg("service", "SharePoint").because_chain(&error.without_url())
}

fn unexpected() -> Problem {
    Problem::new("knowledge.unexpected").arg("service", "SharePoint")
}

/// The answer of a SharePoint that takes the request as nobody's: to the login page, or refused
/// with the header that says where to log in (a 403 without it is about the thing asked for).
fn refused(response: &reqwest::Response) -> bool {
    let status = response.status();
    status.as_u16() == 401 || status.is_redirection() || (status.as_u16() == 403 && response.headers().contains_key("x-forms_based_auth_required"))
}

/// What an error answer says: `{"odata.error": {"message": {"value": …}}}`, or the newer API's
/// `{"error": {"message": …}}`.
fn message(body: &str) -> String {
    let body: Value = serde_json::from_str(body).unwrap_or_default();
    let said = [&body["odata.error"]["message"]["value"], &body["error"]["message"]["value"], &body["error"]["message"]];
    said.iter().find_map(|m| m.as_str()).unwrap_or_default().to_string()
}

/// Where something is: the address of its host (the main one, or OneDrive's) and its path there,
/// not encoded: "/sites/dev/Shared Documents/設計書.xlsx". The site at the top is "".
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Place {
    host: String,
    path: String,
}

impl Place {
    /// The place of `path`: OneDrive's "/personal/…" paths are on a host of their own.
    fn of(cfg: &config::SharePoint, path: &str) -> Place {
        let path = path.trim().trim_matches('/');
        let personal = path.get(..9).is_some_and(|start| start.eq_ignore_ascii_case("personal/"));
        let host = personal.then(|| onedrive(&cfg.url)).flatten().unwrap_or_else(|| cfg.url.clone());
        Place { host, path: if path.is_empty() { String::new() } else { format!("/{path}") } }
    }

    /// The place a link points to, when it is on SharePoint's main address or OneDrive's.
    fn of_link(cfg: &config::SharePoint, link: &url::Url) -> Option<Place> {
        let origin = link.origin().ascii_serialization();
        let host = [Some(cfg.url.clone()), onedrive(&cfg.url)].into_iter().flatten().find(|host| host.eq_ignore_ascii_case(&origin))?;
        let path = percent_encoding::percent_decode_str(link.path()).decode_utf8_lossy();
        let path = path.trim_matches('/');
        Some(Place { host, path: if path.is_empty() { String::new() } else { format!("/{path}") } })
    }

    fn url(&self) -> String {
        format!("{}{}", self.host, encoded(&self.path))
    }

    /// What `read` takes for it.
    fn id(&self) -> String {
        format!("sharepoint:{}", if self.path.is_empty() { "/" } else { &self.path })
    }

    fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or_default()
    }

    fn parent(&self) -> Place {
        let path = self.path.rsplit_once('/').map_or("", |(above, _)| above);
        Place { host: self.host.clone(), path: path.to_string() }
    }

    fn child(&self, name: &str) -> Place {
        Place { host: self.host.clone(), path: format!("{}/{name}", self.path) }
    }
}

/// "/a b/c" -> "/a%20b/c"; "" stays "".
fn encoded(path: &str) -> String {
    let encoded = encode_path(path);
    if encoded.is_empty() { encoded } else { format!("/{encoded}") }
}

/// A path as a string in an API address: `'…'`, its quotes doubled, encoded.
fn quoted(text: &str) -> String {
    format!("'{}'", encode(&text.replace('\'', "''")))
}

/// The address of the users' OneDrive sites beside `url`: https://x.sharepoint.com ->
/// https://x-my.sharepoint.com (None: `url` is not such an address).
fn onedrive(url: &str) -> Option<String> {
    let (scheme, host) = url.split_once("://")?;
    let (tenant, rest) = host.split_once(".sharepoint.")?;
    (!tenant.ends_with("-my")).then(|| format!("{scheme}://{tenant}-my.sharepoint.{rest}"))
}

/// "2026-11-19T10:26:57Z" -> "2026-11-19".
fn day(value: &Value) -> String {
    value.as_str().map(|d| d.chars().take(10).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests;
