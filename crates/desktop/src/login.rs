//! The login windows: on a site's login page, with its session's cookies for the app.
//!
//! Never logs cookie values, and strips query strings from logged URLs (they carry auth codes).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use tauri::{AppHandle, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use url::Url;

use app_shared::knowledge::protocol::{Ask, WindowState};
use app_shared::problem::Problem;
use serde_json::Value;

/// destroy() frees a window's label only later, so every login window gets a label of its own.
static WINDOWS: AtomicUsize = AtomicUsize::new(0);

/// A login window, and what it told about itself. Its address says less than it seems on macOS:
/// WKWebView has none after a page could not be opened, and gives the address it is still loading
/// as the current one.
pub struct LoginWindow {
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
    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// The page it shows (None: none yet, one that is still loading does not count).
    pub fn page(&self) -> Option<Url> {
        self.page.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Open another login page in it.
    pub fn go(&self, url: Url) -> tauri::Result<()> {
        *self.page.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.window.navigate(url)
    }
}

/// A window on the login page at `url` (Tachyon's, or one of the company's systems'): it starts
/// blank, offers the saved passwords and is watched like the app's other WebViews. `name`: whose
/// login it is, for its title; `visible`: false for a silent login.
pub fn open_login_window(app: &AppHandle, label: &str, name: &str, visible: bool, url: Url) -> Result<LoginWindow, Problem> {
    let label = format!("{label}-{}", WINDOWS.fetch_add(1, Ordering::Relaxed));
    let page = Arc::new(Mutex::new(None));
    let shown = page.clone();
    let window = crate::window::common(app, WebviewWindowBuilder::new(app, label, crate::window::blank_page()))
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
    crate::window::offer_saved_passwords(&window);
    crate::window::watch_webview(&window);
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
pub fn cookie_header(window: &WebviewWindow, base: &Url) -> Result<String, Problem> {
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

/// The login windows the knowledge library asked for (app_shared::knowledge::protocol), by their
/// numbers.
pub struct LoginWindows {
    app: AppHandle,
    open: Mutex<HashMap<u64, Arc<LoginWindow>>>,
    next: AtomicU64,
}

impl LoginWindows {
    pub fn new(app: AppHandle) -> Self {
        Self { app, open: Mutex::default(), next: AtomicU64::new(1) }
    }

    fn open(&self) -> MutexGuard<'_, HashMap<u64, Arc<LoginWindow>>> {
        self.open.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn window(&self, id: u64) -> Result<Arc<LoginWindow>, Problem> {
        self.open().get(&id).cloned().ok_or_else(|| Problem::new("login.closed"))
    }

    pub fn close(&self, id: u64) {
        let window = self.open().remove(&id);
        if let Some(window) = window {
            let _ = window.destroy();
        }
    }

    /// The answer to what the library asks about a login window. It may wait for the UI thread:
    /// never call it from there.
    pub fn answer(&self, ask: Ask) -> Result<Value, Problem> {
        match ask {
            Ask::OpenWindow { label, name, visible, url } => {
                let window = open_login_window(&self.app, &label, &name, visible, address(&url)?)?;
                let id = self.next.fetch_add(1, Ordering::Relaxed);
                self.open().insert(id, Arc::new(window));
                Ok(id.into())
            }
            Ask::Go { window, name, url } => {
                let window = self.window(window)?;
                let _ = window.set_title(&format!("{name} login"));
                window.go(address(&url)?).map_err(|e| Problem::new("login.page").arg("name", &name).because(e))?;
                Ok(Value::Null)
            }
            Ask::Window { window, base } => {
                let mut now = WindowState { closed: true, ..WindowState::default() };
                if let Some(window) = self.window(window).ok().filter(|window| !window.closed()) {
                    now.closed = false;
                    match cookie_header(&window, &address(&base)?) {
                        Ok(cookies) => now.cookies = Some(cookies),
                        Err(e) => now.error = Some(e),
                    }
                    now.page = window.page().map(String::from);
                }
                serde_json::to_value(now).map_err(Problem::error)
            }
            Ask::Save { .. } | Ask::Register { .. } => Err(Problem::error("not about a login window")),
        }
    }
}

fn address(url: &str) -> Result<Url, Problem> {
    url.parse().map_err(|e| Problem::new("login.bad_url").arg("url", url).because(e))
}

pub fn without_query(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
