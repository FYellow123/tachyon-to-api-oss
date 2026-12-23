//! Log in to Tachyon in a WebView window and hand its session cookies to the Tachyon client.
//!
//! The WebView profile keeps the Auth0 (SSO) session, so after the first login a hidden window
//! logs in again in 1-2 s without any input; when that fails, a visible window asks the user.
//! Opening `/api/auth/login/{workspace}` always runs a fresh Auth0 round trip and yields new
//! session cookies, even while the old ones are still valid.
//!
//! Never logs cookie values, and strips query strings from logged URLs (they carry auth codes).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use url::Url;

use crate::net::ThroughProxy;
use crate::config::Config;
use crate::problem::Problem;
use crate::tachyon::{error_chain, Authenticator, LoginError, LoginFuture};

const SILENT_TIMEOUT: Duration = Duration::from_secs(45);
/// A silent login gives up once the page stops moving on a non-Tachyon page (a login form).
const SILENT_STUCK: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_secs(1);
/// How often the login check may fail to reach Tachyon before the login counts as failed (the
/// corporate proxy now and then answers 407 for a moment; the check is repeated at the next poll).
const CHECK_RETRIES: u32 = 4;

/// Why a login in a window did not work.
#[derive(Debug)]
enum Failure {
    /// The window got to Tachyon and the app's own check of the login did not: the app's
    /// requests leave another way than the window's (a proxy only the window finds, none where
    /// one is needed). Logging in again in a window changes nothing about that.
    Unreached(Problem),
    /// The user closed the window that waited for them: they do not want to log in.
    Closed,
    Other(Problem),
}

fn window_gone() -> Problem {
    Problem::new("login.closed")
}

impl Failure {
    fn reason(self) -> Problem {
        match self {
            Failure::Unreached(reason) | Failure::Other(reason) => reason,
            Failure::Closed => window_gone(),
        }
    }
}

impl From<Failure> for LoginError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Closed => LoginError::Declined,
            other => LoginError::Failed(other.reason()),
        }
    }
}

impl From<Problem> for Failure {
    fn from(reason: Problem) -> Self {
        Failure::Other(reason)
    }
}

/// destroy() frees a window's label only later, so every login window gets a label of its own.
static WINDOWS: AtomicUsize = AtomicUsize::new(0);

/// A login window, and what it told about itself. Its address says less than it seems on macOS:
/// WKWebView has none after a page could not be opened, and gives the address it is still loading
/// as the current one.
pub(crate) struct LoginWindow {
    window: WebviewWindow,
    closed: Arc<AtomicBool>,
    page: Arc<Mutex<Option<Url>>>,
}

impl std::ops::Deref for LoginWindow {
    type Target = WebviewWindow;

    fn deref(&self) -> &WebviewWindow {
        &self.window
    }
}

impl LoginWindow {
    /// The user closed it, or it is gone.
    pub(crate) fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// The page it shows (None: none yet, one that is still loading does not count).
    pub(crate) fn page(&self) -> Option<Url> {
        self.page.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Open another login page in it.
    pub(crate) fn go(&self, url: Url) -> tauri::Result<()> {
        *self.page.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.window.navigate(url)
    }
}

/// A window on the login page at `url` (Tachyon's, or one of the company's systems'): it starts
/// blank, offers the saved passwords and is watched like the app's other WebViews. `name`: whose
/// login it is, for its title; `visible`: false for a silent login.
pub(crate) fn open_login_window(app: &AppHandle, label: &str, name: &str, visible: bool, url: Url) -> Result<LoginWindow, Problem> {
    let label = format!("{label}-{}", WINDOWS.fetch_add(1, Ordering::Relaxed));
    let page = Arc::new(Mutex::new(None));
    let shown = page.clone();
    let window = crate::app::devtools(WebviewWindowBuilder::new(app, label, crate::app::blank_page()))
        // Started: the window has begun to show the page, after the server's redirects.
        .on_page_load(move |_, load| *shown.lock().unwrap_or_else(|e| e.into_inner()) = Some(load.url().clone()))
        .on_navigation(|url| {
            log::debug!("login window: {}", without_query(url.as_str()));
            true
        })
        .title(format!("{name} login"))
        .inner_size(1000.0, 760.0)
        .visible(visible)
        .build()
        .map_err(|e| Problem::new("login.window").because(e))?;
    crate::app::offer_saved_passwords(&window);
    crate::app::watch_webview(&window);
    if let Err(e) = window.navigate(url) {
        let _ = window.destroy();
        return Err(Problem::new("login.page").arg("name", name).because(e));
    }
    let closed = Arc::new(AtomicBool::new(false));
    let gone = closed.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed) {
            gone.store(true, Ordering::SeqCst);
        }
    });
    Ok(LoginWindow { window, closed, page })
}

/// The cookies the window's session has for `base`, as a Cookie header. On Windows this blocks
/// until the UI thread answers: never call it from there.
pub(crate) fn cookie_header(window: &WebviewWindow, base: &Url) -> Result<String, Problem> {
    #[cfg(windows)]
    let cookies = window.cookies_for_url(base.clone());
    // wry's cookies_for_url on macOS keeps only the cookies whose domain is exactly the host:
    // it drops a parent domain's cookies such as SharePoint's rtFa (.sharepoint.com), without
    // which SharePoint does not take the session.
    #[cfg(not(windows))]
    let cookies = window.cookies().map(|all| all.into_iter().filter(|c| sent_to(c, base)).collect::<Vec<_>>());
    let cookies = cookies.map_err(|e| Problem::new("login.cookies").because(e))?;
    Ok(cookies.iter().map(|c| format!("{}={}", c.name(), c.value())).collect::<Vec<_>>().join("; "))
}

/// Whether a browser sends `cookie` with a request to `url`. The cookie crate drops a domain's
/// leading dot, so a host-only cookie counts as a domain cookie: it may go to subdomains too.
#[cfg_attr(windows, allow(dead_code))]
fn sent_to(cookie: &cookie::Cookie<'_>, url: &Url) -> bool {
    let Some(host) = url.host_str() else { return false };
    let domain = match cookie.domain() {
        Some(domain) => domain.eq_ignore_ascii_case(host) || host.to_ascii_lowercase().ends_with(&format!(".{}", domain.to_ascii_lowercase())),
        None => true,
    };
    let path = cookie.path().is_none_or(|p| {
        let p = p.trim_end_matches('/');
        url.path() == p || url.path().starts_with(&format!("{p}/"))
    });
    let secure = !cookie.secure().unwrap_or_default() || url.scheme() == "https";
    domain && path && secure
}

/// What a login is doing, for the app's status.
#[derive(Debug, Clone)]
pub enum LoginEvent {
    Started(LoginStart),
    Succeeded,
    Failed(Problem),
    /// The user closed the login window: nothing logs in until they log in themselves.
    Declined,
}

/// How a login starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginStart {
    /// In a hidden window: nobody is asked for anything.
    Silent,
    /// In a window that waits for the user, because the silent login failed.
    Window,
    /// In a window the user asked for (they log in after logging out).
    AskedWindow,
}

pub type LoginObserver = Arc<dyn Fn(LoginEvent) + Send + Sync>;

#[derive(Clone)]
pub struct WebviewLogin {
    app: AppHandle,
    base_url: String,
    workspace: String,
    interactive_timeout: Duration,
    /// False: never show a window (the watchdog cleans up only if the silent login works).
    interactive: bool,
    http: reqwest::Client,
    observer: Option<LoginObserver>,
}

impl WebviewLogin {
    pub fn new(app: AppHandle, cfg: &Config) -> Self {
        Self {
            app,
            base_url: cfg.tachyon.base_url.clone(),
            workspace: cfg.tachyon.workspace.clone(),
            interactive_timeout: Duration::from_secs_f64(cfg.login.timeout_seconds),
            interactive: true,
            http: crate::net::client()
                .connect_timeout(Duration::from_secs(30))
                .timeout(Duration::from_secs(60))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("HTTP client for the login check"),
            observer: None,
        }
    }

    /// Report every login's progress to `observer`.
    pub fn observed(mut self, observer: LoginObserver) -> Self {
        self.observer = Some(observer);
        self
    }

    fn emit(&self, event: LoginEvent) {
        if let Some(observer) = &self.observer {
            observer(event);
        }
    }

    /// Only ever log in with a hidden window.
    pub fn silent_only(mut self) -> Self {
        self.interactive = false;
        self
    }

    /// Try a silent login first, then fall back to a visible window: not when it is the app
    /// that cannot reach Tachyon (see Failure::Unreached), which the user cannot help in a window.
    async fn login_any(&self) -> Result<String, LoginError> {
        self.emit(LoginEvent::Started(LoginStart::Silent));
        let result = match self.attempt(false).await {
            Ok(cookie) => Ok(cookie),
            Err(e) if !self.interactive => Err(e),
            Err(Failure::Unreached(reason)) => {
                log::info!("silent login failed ({reason}); the app does not reach Tachyon, no login window");
                Err(Failure::Unreached(reason))
            }
            Err(e) => {
                log::info!("silent login failed ({})", e.reason());
                log::warn!(">>> Please log in to Tachyon in the window that just opened <<<");
                self.emit(LoginEvent::Started(LoginStart::Window));
                self.attempt(true).await
            }
        };
        self.finish(result)
    }

    /// Straight to a visible window: after logging out, the WebView has no SSO session left,
    /// so a silent login would only wait until it gives up.
    async fn login_visible(&self) -> Result<String, LoginError> {
        if !self.interactive {
            return self.login_any().await;
        }
        self.emit(LoginEvent::Started(LoginStart::AskedWindow));
        let result = self.attempt(true).await;
        self.finish(result)
    }

    /// Only the hidden window, and no word of a failure: the caller leaves the user logged out
    /// (they closed the login window in an earlier run).
    async fn login_hidden(&self) -> Result<String, LoginError> {
        self.emit(LoginEvent::Started(LoginStart::Silent));
        match self.attempt(false).await {
            Ok(cookie) => {
                self.emit(LoginEvent::Succeeded);
                Ok(cookie)
            }
            Err(e) => {
                let reason = e.reason();
                log::info!("silent login failed ({reason}); the user closed the login window before, not asking again");
                Err(LoginError::Failed(reason))
            }
        }
    }

    fn finish(&self, result: Result<String, Failure>) -> Result<String, LoginError> {
        let result = result.map_err(LoginError::from);
        self.emit(match &result {
            Ok(_) => LoginEvent::Succeeded,
            Err(LoginError::Declined) => LoginEvent::Declined,
            Err(LoginError::Failed(e)) => LoginEvent::Failed(e.clone()),
        });
        result
    }

    async fn attempt(&self, interactive: bool) -> Result<String, Failure> {
        let bad_url = |e: url::ParseError| Problem::new("login.bad_url").arg("url", &self.base_url).because(e);
        let base = Url::parse(&self.base_url).map_err(bad_url)?;
        let mut url = base.join(&format!("api/auth/login/{}", self.workspace)).map_err(bad_url)?;
        url.query_pairs_mut().append_pair("returnTo", "/chats/new");
        let window = open_login_window(&self.app, "tachyon-login", "Tachyon", interactive, url)?;
        let mode = if interactive { "visible window" } else { "hidden window" };
        log::info!("logging in to Tachyon ({mode})");
        // Only the user's own close says they do not want to log in: a window that went away
        // otherwise (its WebView died) is a failed login.
        let closed = Arc::new(AtomicBool::new(false));
        if interactive {
            let closed = closed.clone();
            window.on_window_event(move |event| {
                if matches!(event, WindowEvent::CloseRequested { .. }) {
                    closed.store(true, Ordering::SeqCst);
                }
            });
        }

        let started = Instant::now();
        let limit = if interactive { self.interactive_timeout } else { SILENT_TIMEOUT };
        let (mut last_url, mut last_change) = (String::new(), Instant::now());
        // How often the check did not reach Tachyon, and why the last time (None: it did).
        let (mut unreached, mut unreachable) = (0, None);
        let result = loop {
            if started.elapsed() > limit {
                // A check that waits for its connection can take the whole time by itself.
                break Err(unreachable.take().unwrap_or_else(|| Problem::new("login.timeout").arg("seconds", limit.as_secs()).into()));
            }
            tokio::time::sleep(POLL).await;
            let Ok(current) = window.url() else {
                break Err(if closed.load(Ordering::SeqCst) { Failure::Closed } else { window_gone().into() });
            };
            let current = current.to_string();
            if current != last_url {
                last_url.clone_from(&current);
                last_change = Instant::now();
            }
            if self.on_tachyon(&current) {
                let header = match cookie_header(&window, &base) {
                    Ok(header) => header,
                    Err(e) => break Err(e.into()),
                };
                match self.logged_in(&header).await {
                    Ok(true) => break Ok(header),
                    Ok(false) => unreachable = None, // the page got here before the session was ready
                    Err(e) => {
                        let failure = check_failure(&e);
                        if !e.is_connect() || unreached + 1 >= CHECK_RETRIES {
                            break Err(failure);
                        }
                        unreached += 1;
                        log::warn!("cannot check the login ({}); retrying", error_chain(&e));
                        unreachable = Some(failure);
                    }
                }
            } else if !interactive && current != "about:blank" && last_change.elapsed() > SILENT_STUCK {
                break Err(Problem::new("login.needs_input").into());
            }
        };
        let _ = window.destroy();
        if result.is_ok() {
            log::info!("Tachyon login succeeded in {:.1}s ({mode})", started.elapsed().as_secs_f64());
        }
        result
    }

    fn on_tachyon(&self, url: &str) -> bool {
        let path = without_query(url);
        path.starts_with(&self.base_url)
            && !path.contains("/api/auth/")
            && !path.trim_end_matches('/').ends_with("/login")
    }

    async fn logged_in(&self, cookie: &str) -> Result<bool, reqwest::Error> {
        let url = format!("{}/api/v2/workspaces/{}/users/me", self.base_url, self.workspace);
        let response = self.http.get(url).header("Cookie", cookie).header("Origin", &self.base_url).send_through_proxy().await?;
        Ok(response.status().as_u16() == 200)
    }
}

impl Authenticator for WebviewLogin {
    fn login(&self) -> LoginFuture {
        let this = self.clone();
        Box::pin(async move { this.login_any().await })
    }

    fn login_in_window(&self) -> LoginFuture {
        let this = self.clone();
        Box::pin(async move { this.login_visible().await })
    }

    fn login_silently(&self) -> LoginFuture {
        let this = self.clone();
        Box::pin(async move { this.login_hidden().await })
    }
}

/// The login check's request failed. The proxy's 407 is not Unreached: it passes by itself,
/// and until then the visible window is where the check is repeated.
fn check_failure(error: &reqwest::Error) -> Failure {
    let reason = Problem::new("login.check").because_chain(error);
    match error.is_connect() && !crate::net::proxy_refused(error) {
        true => Failure::Unreached(reason),
        false => Failure::Other(reason),
    }
}

fn without_query(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::refusing_proxy;

    #[test]
    fn a_parent_domains_cookie_goes_with_the_session() {
        let base = Url::parse("https://contoso.sharepoint.com/").unwrap();
        let cookie = |s: &str| cookie::Cookie::parse(s.to_owned()).unwrap();
        assert!(sent_to(&cookie("FedAuth=1; Domain=contoso.sharepoint.com; Path=/; Secure"), &base));
        assert!(sent_to(&cookie("rtFa=1; Domain=.sharepoint.com; Path=/; Secure"), &base));
        assert!(sent_to(&cookie("a=1; Domain=CONTOSO.sharepoint.com"), &base));
        assert!(!sent_to(&cookie("a=1; Domain=contoso-my.sharepoint.com; Path=/"), &base));
        assert!(!sent_to(&cookie("a=1; Domain=evilsharepoint.com"), &base));
        assert!(!sent_to(&cookie("a=1; Domain=.login.microsoftonline.com"), &base));
        assert!(!sent_to(&cookie("a=1; Domain=contoso.sharepoint.com; Path=/sites"), &base));
        assert!(sent_to(&cookie("a=1; Domain=contoso.sharepoint.com; Path=/sites"), &Url::parse("https://contoso.sharepoint.com/sites/x").unwrap()));
        assert!(!sent_to(&cookie("a=1; Domain=contoso.sharepoint.com; Path=/sites"), &Url::parse("https://contoso.sharepoint.com/sitesx").unwrap()));
        assert!(!sent_to(&cookie("a=1; Domain=gen-ai.example.com; Secure"), &Url::parse("http://gen-ai.example.com/").unwrap()));
    }

    #[tokio::test]
    async fn only_a_check_that_reaches_nothing_keeps_the_login_window_away() {
        // Nothing listens there: the app has no way to Tachyon.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        drop(listener);
        let error = crate::net::builder().no_proxy().build().unwrap().get(&url).send().await.unwrap_err();
        assert!(matches!(check_failure(&error), Failure::Unreached(_)), "{error:?}");

        // The proxy's 407 passes: the window stays the place to wait for it.
        let (proxy, _) = refusing_proxy(usize::MAX).await;
        let http = crate::net::builder().proxy(reqwest::Proxy::all(&proxy).unwrap()).build().unwrap();
        let error = http.get("https://tachyon.invalid/").send().await.unwrap_err();
        match check_failure(&error) {
            Failure::Other(reason) => {
                let reason = reason.to_string();
                assert!(reason.starts_with("cannot check the login (") && reason.contains("proxy authorization required"), "{reason}");
            }
            unreached => panic!("{unreached:?}"),
        }
    }
}
