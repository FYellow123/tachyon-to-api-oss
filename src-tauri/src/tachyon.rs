//! Client for the Tachyon web backend, authenticated with the web app's session cookies.

mod chat;
mod cookies;
mod error;
mod files;
mod http;
mod models;
mod section;
mod sessions;
mod tabs;
#[cfg(test)]
mod test_support;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::Stream;
use serde_json::Value;
use tokio_util::task::TaskTracker;

use crate::config::Config;
use cookies::CookieJar;
use sessions::Pool;

pub use chat::message_body;
pub use error::{error_chain, error_text, ErrorKind, TachyonError};
#[cfg(test)]
pub(crate) use tabs::read_tab_ids;
pub use tabs::TabList;

const MODELS_TTL: Duration = Duration::from_secs(600);
/// A request that cannot reach Tachyon is sent again for about this many retry delays (seconds
/// in the app) and at least CONNECT_RETRIES times: the corporate proxy answers 407 for a
/// stretch now and then (21 s and more on a colleague's PC, 2026-11-12), which fails at once,
/// while a connection that times out takes its 30 s per try.
const CONNECT_RETRY_FOR: u32 = 60;
const CONNECT_RETRIES: u32 = 4;
/// The wait before the next try grows by one retry delay per try, up to this many.
const CONNECT_RETRY_STEP: u32 = 5;

/// Why a login did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginError {
    /// The user closed the login window: they do not want to log in, so nothing asks again
    /// until they log in themselves.
    Declined,
    Failed(crate::problem::Problem),
}

pub type LoginFuture = Pin<Box<dyn Future<Output = Result<String, LoginError>> + Send>>;

/// Produces a fresh Cookie header for Tachyon: the WebView login in the app, a fake in tests.
pub trait Authenticator: Send + Sync {
    fn login(&self) -> LoginFuture;

    /// Log in where the user can enter their account (after logging out).
    fn login_in_window(&self) -> LoginFuture {
        self.login()
    }

    /// Log in only if that takes nobody's input.
    fn login_silently(&self) -> LoginFuture {
        self.login()
    }
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub base_url: String,
    pub workspace: String,
    pub timeout: Duration,
    pub session_pool: usize,
    /// Tab ids of pre-created sessions, so a killed app's pool can be deleted on the next start.
    pub pool_file: Option<PathBuf>,
    /// The name of the section of Tachyon's chat list that every chat is created in
    /// (section.rs); empty = in none (tests: the app's settings always name one).
    pub section: String,
    /// The section's id, so the next start uses the same one (also when it was renamed).
    pub section_file: Option<PathBuf>,
}

/// Where a client keeps what must outlive it.
#[derive(Debug, Clone, Default)]
pub struct StateFiles {
    pub pool: Option<PathBuf>,
    pub section: Option<PathBuf>,
}

impl Settings {
    pub fn from_config(cfg: &Config, files: StateFiles) -> Self {
        Self {
            base_url: cfg.tachyon.base_url.clone(),
            workspace: cfg.tachyon.workspace.clone(),
            timeout: Duration::from_secs_f64(cfg.tachyon.timeout_seconds),
            session_pool: cfg.tachyon.session_pool as usize,
            pool_file: files.pool,
            section: cfg.tachyon.section.clone(),
            section_file: files.section,
        }
    }
}

/// A web page Tachyon's built-in web search used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebPage {
    pub url: String,
    pub title: String,
}

pub type EventStream = Pin<Box<dyn Stream<Item = Result<Value, TachyonError>> + Send>>;

#[derive(Clone)]
pub struct TachyonClient {
    inner: Arc<Inner>,
}

struct Inner {
    settings: Settings,
    http: reqwest::Client,
    /// Opens the WebSockets of the reply events: HTTP/1.1 (needed for the upgrade), no read timeout.
    sockets: reqwest::Client,
    auth: Arc<dyn Authenticator>,
    cookies: Mutex<CookieJar>,
    login_lock: tokio::sync::Mutex<()>,
    /// The last /models list fetched, and when.
    models: Mutex<Option<(Arc<Vec<Value>>, Instant)>>,
    pool: Mutex<Pool>,
    /// The id of the app's section, once known (section.rs); held while it is looked up.
    section: tokio::sync::Mutex<Option<String>>,
    tasks: TaskTracker,
    retry_delay: Duration,
    /// How often a reply whose events were cut off is looked up until it is done.
    poll_every: Duration,
    /// Set by close(): no more pre-created sessions (a replaced client may still serve requests).
    closed: AtomicBool,
    /// The user logged out or closed the login window: no automatic login and no pre-created
    /// sessions until login_again().
    signed_out: AtomicBool,
}

impl TachyonClient {
    pub fn new(settings: Settings, auth: Arc<dyn Authenticator>) -> Result<Self, TachyonError> {
        let http = crate::net::client()
            .connect_timeout(Duration::from_secs(30))
            .read_timeout(settings.timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| TachyonError::of(500, crate::problem::Problem::new("tachyon.http_client").because(e)))?;
        let sockets = crate::net::client()
            .connect_timeout(Duration::from_secs(30))
            .http1_only()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| TachyonError::of(500, crate::problem::Problem::new("tachyon.http_client").because(e)))?;
        Ok(Self::with_http(settings, auth, (http, sockets), Duration::from_secs(1)))
    }

    /// `clients`: (for the API, for the WebSockets).
    fn with_http(
        settings: Settings,
        auth: Arc<dyn Authenticator>,
        clients: (reqwest::Client, reqwest::Client),
        retry_delay: Duration,
    ) -> Self {
        let (http, sockets) = clients;
        let pool = Pool::new(TabList::new(settings.pool_file.clone(), TabList::POOLED));
        Self {
            inner: Arc::new(Inner {
                settings,
                http,
                sockets,
                auth,
                cookies: Mutex::new(CookieJar::default()),
                login_lock: tokio::sync::Mutex::new(()),
                models: Mutex::new(None),
                pool: Mutex::new(pool),
                section: tokio::sync::Mutex::new(None),
                tasks: TaskTracker::new(),
                retry_delay,
                poll_every: (retry_delay * 2).max(Duration::from_millis(10)),
                closed: AtomicBool::new(false),
                signed_out: AtomicBool::new(false),
            }),
        }
    }

    /// A client with new settings (and login), for the same user: it keeps the session cookies
    /// and the model list when the Tachyon address and workspace stay the same.
    pub fn reconfigured(&self, settings: Settings, auth: Arc<dyn Authenticator>) -> Result<Self, TachyonError> {
        let same = settings.base_url == self.inner.settings.base_url && settings.workspace == self.inner.settings.workspace;
        let client = Self::new(settings, auth)?;
        client.inner.signed_out.store(self.is_signed_out(), Ordering::SeqCst);
        if same {
            client.inner.cookies.lock().expect("cookie lock").replace(&self.cookie_header());
            let models = self.inner.models.lock().expect("models lock").clone();
            *client.inner.models.lock().expect("models lock") = models;
        }
        Ok(client)
    }

    /// Whether `other` talks to the same Tachyon workspace.
    pub fn same_workspace(&self, other: &TachyonClient) -> bool {
        let (a, b) = (&self.inner.settings, &other.inner.settings);
        a.base_url == b.base_url && a.workspace == b.workspace
    }

    /// Wait for background work, then delete the pre-created sessions.
    pub async fn close(&self) {
        self.inner.closed.store(true, Ordering::SeqCst);
        self.inner.tasks.close();
        self.inner.tasks.wait().await;
        self.delete_pool().await;
    }

    pub fn is_signed_out(&self) -> bool {
        self.inner.signed_out.load(Ordering::SeqCst)
    }

    /// Start logged out (the user logged out in an earlier run).
    pub fn mark_signed_out(&self) {
        self.inner.signed_out.store(true, Ordering::SeqCst);
    }

    /// Log out: stop logging in by itself, delete the pre-created sessions (and the app's
    /// section, if that leaves it empty), forget the cookies.
    /// `before_forgetting` still runs with the session (e.g. deleting attachment holders).
    pub async fn sign_out<F: Future<Output = ()>>(&self, before_forgetting: F) {
        self.inner.signed_out.store(true, Ordering::SeqCst);
        // Sessions being created or deleted in the background still need the cookies.
        self.inner.tasks.close();
        self.inner.tasks.wait().await;
        self.inner.tasks.reopen();
        self.delete_pool().await;
        self.pool().save();
        before_forgetting.await;
        self.delete_empty_section().await;
        self.inner.cookies.lock().expect("cookie lock").replace("");
    }
}

#[cfg(test)]
impl TachyonClient {
    /// A client for a fake server: logged in as "sid=test", no session pool, no retry delay.
    pub(crate) fn for_tests(base_url: &str) -> Self {
        struct TestLogin;
        impl Authenticator for TestLogin {
            fn login(&self) -> LoginFuture {
                Box::pin(async { Ok("sid=new".to_string()) })
            }
        }
        let settings = Settings {
            base_url: base_url.into(),
            workspace: "ws".into(),
            timeout: Duration::from_secs(10),
            session_pool: 0,
            pool_file: None,
            section: String::new(),
            section_file: None,
        };
        let client = Self::with_http(settings, Arc::new(TestLogin), test_clients(), Duration::ZERO);
        client.inner.cookies.lock().unwrap().replace("sid=test");
        client
    }

    /// Wait for background work (e.g. chat deletions).
    pub(crate) async fn settle(&self) {
        while !self.inner.tasks.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

/// HTTP clients for fake servers: (for the API, for the WebSockets).
#[cfg(test)]
fn test_clients() -> (reqwest::Client, reqwest::Client) {
    let builder = || crate::net::builder().no_proxy().redirect(reqwest::redirect::Policy::none());
    (builder().build().unwrap(), builder().http1_only().build().unwrap())
}

#[cfg(test)]
mod tests;
