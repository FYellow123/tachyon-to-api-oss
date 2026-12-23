//! SharePoint's login session in the app. SharePoint has no token a user could make: what the
//! app keeps is the login window's session (its cookies, in memory only). The window's profile
//! remembers the account, so a hidden window gets a new session without the user: when the app
//! starts, and when SharePoint stops accepting the one in use.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use super::connect::{not_recognized, Failure, Trouble};
use crate::app::{publish, App};
use crate::knowledge::{Linked, SharePoint};
use crate::login::{cookie_header, open_login_window, LoginWindow};
use crate::problem::Problem;
use crate::status::{Link, LinkState};

const POLL: Duration = Duration::from_secs(1);
/// The session is asked again at least this often, even when its cookies did not change.
const RECHECK: Duration = Duration::from_secs(5);
/// Less than a search waits for one system (knowledge/search.rs, 45 s): the search must still be
/// there when this gives up, or the failure is not remembered and the next call tries again.
const SILENT_TIMEOUT: Duration = Duration::from_secs(30);
/// A hidden window gives up once it stops moving on a page that is not SharePoint's (a login
/// form: it waits for the user).
const SILENT_STUCK: Duration = Duration::from_secs(10);

/// Wait until `window`'s session is logged in to the SharePoint at `url`: its cookies and whose
/// they are. `silent`: nobody sees the window, so a page that waits for the user ends it.
pub(super) async fn logged_in(app: &AppHandle, window: &LoginWindow, url: &str, limit: Duration, silent: bool) -> Result<(String, String), Failure> {
    let state = app.state::<App>();
    let base = url::Url::parse(&format!("{url}/"))
        .map_err(|e| Failure::Failed(Problem::new("knowledge.bad_address").arg("service", "SharePoint").arg("url", url).because(e)))?;
    let started = Instant::now();
    let (mut last_cookie, mut last_check): (String, Option<Instant>) = (String::new(), None);
    let (mut last_page, mut last_change) = (None, Instant::now());
    let mut trouble = Trouble::default();
    loop {
        if started.elapsed() > limit {
            return Err(Failure::Failed(Problem::new("login.timeout").arg("seconds", limit.as_secs())));
        }
        tokio::time::sleep(POLL).await;
        if window.closed() || !state.running() {
            return Err(Failure::Closed);
        }
        let page = window.page();
        if page != last_page {
            last_page.clone_from(&page);
            last_change = Instant::now();
        }
        // macOS waits only a second for the cookies: one failure says nothing.
        let header = match cookie_header(window, &base) {
            Ok(header) => header,
            Err(e) => match trouble.seen("SharePoint", Some(e), Instant::now()) {
                Some(problem) => return Err(Failure::Failed(problem)),
                None => continue,
            },
        };
        let due = header != last_cookie || last_check.is_none_or(|t| t.elapsed() >= RECHECK);
        // Asked without cookies too: a site that cannot be reached sets none.
        if due {
            last_cookie.clone_from(&header);
            last_check = Some(Instant::now());
            let problem = match SharePoint::identity(url, &header).await {
                Ok(Some(identity)) => return Ok((header, identity.name)),
                Ok(None) => not_recognized("SharePoint", page.as_ref(), &base),
                Err(e) => Some(e),
            };
            // A hidden window has its own, short limit.
            if let Some(problem) = trouble.seen("SharePoint", problem, Instant::now()).filter(|_| !silent) {
                return Err(Failure::Failed(problem));
            }
        }
        let elsewhere = page.is_some_and(|page| page.as_str() != "about:blank" && page.origin() != base.origin());
        if silent && elsewhere && last_change.elapsed() > SILENT_STUCK {
            return Err(Failure::Failed(Problem::new("login.needs_input")));
        }
    }
}

/// A hidden login window, closed when this is dropped: also when the tool call that waits for
/// the login is given up (its client hung up, or the search's time ran out), which drops the
/// login where it waits. Nobody could close a hidden window that was left open.
struct Hidden(LoginWindow);

impl Drop for Hidden {
    fn drop(&mut self) {
        let _ = self.0.destroy();
    }
}

/// Log in again in a hidden window: the new session's cookies (Err: why, for the log).
async fn silent_login(app: &AppHandle) -> Result<String, String> {
    let state = app.state::<App>();
    state.ensure_running().map_err(|e| e.to_string())?;
    let url = state.cfg().knowledge.sharepoint.url.clone();
    let page = url::Url::parse(&format!("{url}{}", Linked::SharePoint.login_path())).map_err(|e| Problem::new("knowledge.bad_address").arg("service", "SharePoint").arg("url", &url).because(e).to_string())?;
    let window = Hidden(open_login_window(app, "sharepoint-login", "SharePoint", false, page).map_err(|e| e.to_string())?);
    log::info!("logging in to SharePoint (hidden window)");
    let started = Instant::now();
    let result = logged_in(app, &window.0, &url, SILENT_TIMEOUT, true).await;
    drop(window);
    match result {
        Ok((cookie, _)) => {
            log::info!("SharePoint login succeeded in {:.1}s (hidden window)", started.elapsed().as_secs_f64());
            Ok(cookie)
        }
        Err(Failure::Closed) => Err("the app is quitting".into()),
        Err(Failure::Failed(e)) => Err(e.to_string()),
    }
}

/// How SharePoint's session is made anew (knowledge/sharepoint.rs asks for it).
pub(crate) fn renewal(app: AppHandle) -> crate::knowledge::Renew {
    Arc::new(move || {
        let app = app.clone();
        Box::pin(async move { silent_login(&app).await })
    })
}

/// The user logged out of Tachyon, which clears every login of the windows' profile: SharePoint's
/// session is forgotten with them, and it waits to be connected again. Not notified: the user
/// did it.
pub(crate) fn signed_out(app: &AppHandle) {
    let state = app.state::<App>();
    state.proxy.sharepoint.sign_out();
    if !state.cfg().knowledge.sharepoint.connected {
        return;
    }
    let mut warned = state.knowledge_warned.lock().unwrap_or_else(|e| e.into_inner());
    if !warned.contains(&Linked::SharePoint) {
        warned.push(Linked::SharePoint);
    }
    *state.status().knowledge.link(Linked::SharePoint) = Link { state: LinkState::Invalid, user: None, error: None };
    drop(warned);
    publish(app);
}
