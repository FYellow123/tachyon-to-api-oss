//! Connecting Confluence / Jira / Bitbucket / Backlog / SharePoint: one login window takes them in
//! turn; once its session is logged in, the app creates a token, keeps it in config.toml and
//! revokes the one it made before. SharePoint has no token: the session itself is kept (in memory),
//! and config.toml only notes that it is connected.

use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use super::{set_mcp, sharepoint, update_knowledge};
use crate::app::{note, note_error, publish, App};
use crate::login::{cookie_header, open_login_window, LoginWindow};
use crate::config;
use crate::knowledge::{self, Auth, Linked, Service};
use crate::problem::Problem;
use crate::status::{Level, Link, LinkState};

const POLL: Duration = Duration::from_secs(1);
/// The session is asked again at least this often, even when its cookies did not change.
const RECHECK: Duration = Duration::from_secs(5);

/// A login window that cannot succeed is closed after this many checks in a row and this long.
const GIVE_UP_CHECKS: u32 = 3;
const GIVE_UP_AFTER: Duration = Duration::from_secs(10);

/// Whether a login window can still succeed: the service may answer the login check with errors (it
/// changed, it cannot be reached), or not know a user who has logged in. The window would stay
/// open on a page where nothing is left to do.
#[derive(Default)]
pub(super) struct Trouble {
    /// When the checks started to go wrong, and how many did since.
    since: Option<(Instant, u32)>,
}

impl Trouble {
    /// What a check at `now` found wrong (None: nothing, the user is still logging in). The
    /// problem comes back once it has lasted: the window is to be closed.
    pub(super) fn seen(&mut self, service: &str, problem: Option<Problem>, now: Instant) -> Option<Problem> {
        let Some(problem) = problem else {
            self.since = None;
            return None;
        };
        log::debug!("{service} login check: {problem}");
        let (first, checks) = self.since.get_or_insert((now, 0));
        *checks += 1;
        (*checks >= GIVE_UP_CHECKS && now.duration_since(*first) >= GIVE_UP_AFTER).then_some(problem)
    }
}

/// `service` does not know a user whose window is back on its own pages. Only for a service whose
/// login is on another site (Backlog, SharePoint): the others show their login form themselves
/// (`left_login`). `page`: what the window shows.
pub(super) fn not_recognized(service: &str, page: Option<&url::Url>, base: &url::Url) -> Option<Problem> {
    page.is_some_and(|page| page.origin() == base.origin()).then(|| Problem::new("login.not_recognized").arg("service", service))
}

/// The window shows another page of `base` than its login page: the user may have logged in.
fn left_login(service: Service, page: Option<&url::Url>, base: &url::Url) -> bool {
    let login = format!("{}{}", base.path().trim_end_matches('/'), service.login_path());
    page.is_some_and(|page| page.origin() == base.origin() && page.path() != login)
}

pub(super) enum Failure {
    /// The user closed the window.
    Closed,
    Failed(Problem),
}

/// Connect `services` one after another in one login window: once the user is logged in (or
/// already was), the app creates a token with the session and keeps it (SharePoint: keeps the
/// session).
pub(crate) async fn connect(app: &AppHandle, services: Vec<Linked>) -> Result<(), Problem> {
    let state = app.state::<App>();
    state.ensure_running()?;
    let Some(&first) = services.first() else { return Ok(()) };
    let Ok(_connecting) = state.connecting.try_lock() else {
        return Err(Problem::new("knowledge.window_open"));
    };
    let before: Vec<Link> = {
        let mut status = state.status();
        services
            .iter()
            .map(|&s| {
                let link = status.knowledge.link(s);
                let was = link.clone();
                link.state = LinkState::Connecting;
                link.error = None;
                was
            })
            .collect()
    };
    publish(app);
    let had_none = {
        let cfg = state.cfg();
        Linked::ALL.iter().all(|s| !s.connected(&cfg.knowledge))
    };

    let window = match open_window(app, first) {
        Ok(window) => window,
        Err(e) => {
            for (&service, was) in services.iter().zip(&before) {
                *state.status().knowledge.link(service) = Link { error: Some(e.clone()), ..was.clone() };
            }
            publish(app);
            return Err(e);
        }
    };
    let mut connected = 0;
    let mut closed = false;
    for (i, (&service, was)) in services.iter().zip(&before).enumerate() {
        let outcome = if closed {
            Err(Failure::Closed)
        } else {
            if i > 0 {
                show(&window, service, &state.cfg().knowledge);
            }
            connect_one(app, &window, service).await
        };
        let link = match outcome {
            Ok(user) => {
                connected += 1;
                let text = format!("connected to {} as {user}", service.label());
                note(app, Level::Info, "knowledge_connected", &[("service", service.id()), ("user", &user)], text);
                // A new token: notified again if it stops working too.
                state.knowledge_warned.lock().unwrap_or_else(|e| e.into_inner()).retain(|s| *s != service);
                Link { state: LinkState::Connected, user: Some(user), error: None }
            }
            Err(Failure::Closed) => {
                closed = true;
                was.clone()
            }
            Err(Failure::Failed(e)) => {
                let text = format!("cannot connect to {}: {e}", service.label());
                note_error(app, Level::Warn, "knowledge_connect_failed", &[("service", service.id())], &e, text);
                Link { error: Some(e), ..was.clone() }
            }
        };
        *state.status().knowledge.link(service) = link;
        publish(app);
    }
    let _ = window.destroy();
    if closed {
        log::info!("the login window was closed");
    }
    // The first connection switches the search on (the user can switch it off again).
    if had_none && connected > 0 && !state.cfg().knowledge.mcp {
        set_mcp(app, true).await?;
    }
    Ok(())
}

fn login_url(service: Linked, cfg: &config::Knowledge) -> Result<url::Url, Problem> {
    let url = format!("{}{}", service.url(cfg), service.login_path());
    url::Url::parse(&url).map_err(|e| Problem::new("knowledge.bad_address").arg("service", service.label()).arg("url", &url).because(e))
}

fn open_window(app: &AppHandle, service: Linked) -> Result<LoginWindow, Problem> {
    let url = login_url(service, &app.state::<App>().cfg().knowledge)?;
    open_login_window(app, "knowledge-login", service.label(), true, url)
}

/// The next service's login page in the same window.
fn show(window: &LoginWindow, service: Linked, cfg: &config::Knowledge) {
    let _ = window.set_title(&format!("{} login", service.label()));
    match login_url(service, cfg) {
        Ok(url) => {
            if let Err(e) = window.go(url) {
                log::warn!("cannot open the {} login page: {e}", service.label());
            }
        }
        Err(e) => log::warn!("{e}"),
    }
}

/// Wait until the window's session is logged in to `service`, then create and keep a token
/// (SharePoint: keep the session). Who it is.
async fn connect_one(app: &AppHandle, window: &LoginWindow, service: Linked) -> Result<String, Failure> {
    let state = app.state::<App>();
    let cfg = state.cfg().clone();
    let limit = Duration::from_secs_f64(cfg.login.timeout_seconds);
    let started = Instant::now();
    log::info!("logging in to {} (login window)", service.label());
    let service = match service {
        Linked::Service(service) => service,
        Linked::SharePoint => {
            let url = cfg.knowledge.sharepoint.url.clone();
            let (cookie, user) = sharepoint::logged_in(app, window, &url, limit, false).await?;
            log::info!("logged in to SharePoint in {:.1}s", started.elapsed().as_secs_f64());
            state.proxy.sharepoint.sign_in(&url, cookie);
            update_knowledge(app, |a| a.sharepoint.connected = true).await.map_err(Failure::Failed)?;
            return Ok(user);
        }
    };
    let settings = service.settings(&cfg.knowledge).clone();
    let base = url::Url::parse(&format!("{}/", settings.url))
        .map_err(|e| Failure::Failed(Problem::new("knowledge.bad_address").arg("service", service.label()).arg("url", &settings.url).because(e)))?;
    let (mut last_cookie, mut last_check): (String, Option<Instant>) = (String::new(), None);
    let mut trouble = Trouble::default();
    let (cookie, identity) = loop {
        if started.elapsed() > limit {
            return Err(Failure::Failed(Problem::new("login.timeout").arg("seconds", limit.as_secs())));
        }
        tokio::time::sleep(POLL).await;
        if window.closed() || !state.running() {
            return Err(Failure::Closed);
        }
        // macOS waits only a second for the cookies: one failure says nothing.
        let header = match cookie_header(window, &base) {
            Ok(header) => header,
            Err(e) => match trouble.seen(service.label(), Some(e), Instant::now()) {
                Some(problem) => return Err(Failure::Failed(problem)),
                None => continue,
            },
        };
        let due = header != last_cookie || last_check.is_none_or(|t| t.elapsed() >= RECHECK);
        // Asked without cookies too: a site that cannot be reached sets none.
        if !due {
            continue;
        }
        last_cookie.clone_from(&header);
        last_check = Some(Instant::now());
        let page = window.page();
        let problem = match knowledge::identity(service, &settings.url, Auth::Cookie(&header)).await {
            Ok(Some(identity)) => break (header, identity),
            Ok(None) if service == Service::Backlog => not_recognized(service.label(), page.as_ref(), &base),
            Ok(None) if left_login(service, page.as_ref(), &base) && knowledge::signed_in(service, &settings.url, &header).await => {
                Some(Problem::new("login.not_recognized").arg("service", service.label()))
            }
            Ok(None) => None,
            Err(e) => Some(e),
        };
        if let Some(problem) = trouble.seen(service.label(), problem, Instant::now()) {
            return Err(Failure::Failed(problem));
        }
    };
    log::info!("logged in to {} in {:.1}s", service.label(), started.elapsed().as_secs_f64());
    let slug = identity.slug.as_deref();
    // The token has to work before anything there was is touched: what goes wrong until then leaves
    // the user with the connection they had.
    let name = knowledge::token_name();
    let (created, user) = knowledge::working_token(service, &settings.url, &cookie, slug, &name).await.map_err(Failure::Failed)?;
    let saved = update_knowledge(app, |a| {
        let s = service.settings_mut(a);
        s.token = created.token.clone();
        s.token_id = created.id.clone();
    })
    .await;
    if let Err(e) = saved {
        knowledge::discard(service, &settings.url, &cookie, slug, &created).await;
        return Err(Failure::Failed(e));
    }
    log::info!("created a {} token for the app", service.label());
    knowledge::revoke_older(service, &settings.url, &cookie, slug, &settings.token_id, &created, &name).await;
    // A Backlog session does not say who it is: the new key does.
    Ok(if user.name.is_empty() { identity.name } else { user.name })
}

#[cfg(test)]
mod tests;
