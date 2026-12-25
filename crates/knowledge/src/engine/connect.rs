//! Connecting Confluence / Jira / Bitbucket / Backlog / SharePoint: one login window takes them in
//! turn; once its session is logged in, the app creates a token, keeps it in the settings and
//! revokes the one it made before. SharePoint has no token: the session itself is kept (in memory),
//! and the settings only note that it is connected.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

use app_shared::knowledge::protocol::{Ask, Event, Host, WindowState};
use app_shared::knowledge::{Level, Link, LinkState};

use super::{lock, Engine};
use crate::problem::Problem;
use crate::{config, Auth, Linked, Service};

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

/// A login window of the app's, closed when this is dropped: also when the tool call that waits
/// for a login is given up (its client hung up, or the search's time ran out), which drops the
/// login where it waits. Nobody could close a hidden window that was left open.
pub(super) struct Window {
    host: Arc<dyn Host>,
    id: u64,
}

impl Drop for Window {
    fn drop(&mut self) {
        self.host.event(Event::CloseWindow { window: self.id });
    }
}

/// What a login window tells of itself.
pub(super) struct Seen {
    pub closed: bool,
    pub page: Option<url::Url>,
    pub cookies: Result<String, Problem>,
}

fn login_url(service: Linked, cfg: &config::Knowledge) -> Result<url::Url, Problem> {
    let url = format!("{}{}", service.url(cfg), service.login_path());
    url::Url::parse(&url).map_err(|e| Problem::new("knowledge.bad_address").arg("service", service.label()).arg("url", &url).because(e))
}

impl Engine {
    /// Connect `services` one after another in one login window: once the user is logged in (or
    /// already was), the app creates a token with the session and keeps it (SharePoint: keeps the
    /// session).
    pub(super) async fn connect(self: &Arc<Self>, services: Vec<Linked>) -> Result<(), Problem> {
        self.ensure_running()?;
        let Some(&first) = services.first() else { return Ok(()) };
        let Ok(_connecting) = self.connecting.try_lock() else {
            return Err(Problem::new("knowledge.window_open"));
        };
        let before: Vec<Link> = {
            let mut status = self.status();
            services
                .iter()
                .map(|&s| {
                    let link = status.link(s);
                    let was = link.clone();
                    link.state = LinkState::Connecting;
                    link.error = None;
                    was
                })
                .collect()
        };
        self.publish();
        let had_none = {
            let cfg = self.cfg();
            Linked::ALL.iter().all(|s| !s.connected(&cfg))
        };

        let window = match self.open_window("knowledge-login", first, true).await {
            Ok(window) => window,
            Err(e) => {
                for (&service, was) in services.iter().zip(&before) {
                    *self.status().link(service) = Link { error: Some(e.clone()), ..was.clone() };
                }
                self.publish();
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
                    self.show_login(&window, service).await;
                }
                self.connect_one(&window, service).await
            };
            let link = match outcome {
                Ok(user) => {
                    connected += 1;
                    let text = format!("connected to {} as {user}", service.label());
                    self.note(Level::Info, "knowledge_connected", &[("service", service.id()), ("user", &user)], text);
                    // A new token: notified again if it stops working too.
                    lock(&self.warned).retain(|s| *s != service);
                    Link { state: LinkState::Connected, user: Some(user), error: None }
                }
                Err(Failure::Closed) => {
                    closed = true;
                    was.clone()
                }
                Err(Failure::Failed(e)) => {
                    let text = format!("cannot connect to {}: {e}", service.label());
                    self.note_error(Level::Warn, "knowledge_connect_failed", &[("service", service.id())], &e, text);
                    Link { error: Some(e), ..was.clone() }
                }
            };
            *self.status().link(service) = link;
            self.publish();
        }
        drop(window);
        if closed {
            log::info!("the login window was closed");
        }
        // The first connection switches the search on (the user can switch it off again).
        if had_none && connected > 0 && !self.cfg().mcp {
            self.set_mcp(true).await?;
        }
        Ok(())
    }

    /// Open the login page of `service` in a window of the app's.
    pub(super) async fn open_window(&self, label: &str, service: Linked, visible: bool) -> Result<Window, Problem> {
        let url = login_url(service, &self.cfg())?;
        let ask = Ask::OpenWindow { label: label.into(), name: service.label().into(), visible, url: url.into() };
        let host = self.host.clone();
        // Made where the answer comes in: given up meanwhile, the window is closed with it.
        let opened = tokio::task::spawn_blocking(move || {
            let id = host.ask(ask)?;
            let id = id.as_u64().ok_or_else(|| Problem::error("the login window has no number"))?;
            Ok(Window { host, id })
        });
        opened.await.map_err(Problem::error)?
    }

    /// The next service's login page in the same window.
    async fn show_login(&self, window: &Window, service: Linked) {
        let url = match login_url(service, &self.cfg()) {
            Ok(url) => url,
            Err(e) => return log::warn!("{e}"),
        };
        if let Err(e) = self.ask::<Value>(Ask::Go { window: window.id, name: service.label().into(), url: url.into() }).await {
            log::warn!("cannot open the {} login page: {e}", service.label());
        }
    }

    /// How the window is doing, with its session's cookies for `base`.
    pub(super) async fn look(&self, window: &Window, base: &url::Url) -> Seen {
        match self.ask::<WindowState>(Ask::Window { window: window.id, base: base.to_string() }).await {
            Ok(state) => Seen {
                closed: state.closed,
                page: state.page.and_then(|page| page.parse().ok()),
                cookies: state.cookies.ok_or_else(|| state.error.unwrap_or_else(|| Problem::new("login.cookies"))),
            },
            Err(e) => Seen { closed: false, page: None, cookies: Err(e) },
        }
    }

    /// Wait until the window's session is logged in to `service`, then create and keep a token
    /// (SharePoint: keep the session). Who it is.
    async fn connect_one(&self, window: &Window, service: Linked) -> Result<String, Failure> {
        let cfg = self.cfg();
        let limit = *lock(&self.login_wait);
        let started = Instant::now();
        log::info!("logging in to {} (login window)", service.label());
        let service = match service {
            Linked::Service(service) => service,
            Linked::SharePoint => {
                let url = cfg.sharepoint.url.clone();
                let (cookie, user) = self.sharepoint_logged_in(window, &url, limit, false).await?;
                log::info!("logged in to SharePoint in {:.1}s", started.elapsed().as_secs_f64());
                self.library.sharepoint.sign_in(&url, cookie);
                self.update(|a| a.sharepoint.connected = true).await.map_err(Failure::Failed)?;
                return Ok(user);
            }
        };
        let settings = service.settings(&cfg).clone();
        let base = url::Url::parse(&format!("{}/", settings.url))
            .map_err(|e| Failure::Failed(Problem::new("knowledge.bad_address").arg("service", service.label()).arg("url", &settings.url).because(e)))?;
        let (mut last_cookie, mut last_check): (String, Option<Instant>) = (String::new(), None);
        let mut trouble = Trouble::default();
        let (cookie, identity) = loop {
            if started.elapsed() > limit {
                return Err(Failure::Failed(Problem::new("login.timeout").arg("seconds", limit.as_secs())));
            }
            tokio::time::sleep(POLL).await;
            let seen = self.look(window, &base).await;
            if seen.closed || !self.running() {
                return Err(Failure::Closed);
            }
            // macOS waits only a second for the cookies: one failure says nothing.
            let header = match seen.cookies {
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
            let page = seen.page;
            let problem = match crate::identity(service, &settings.url, Auth::Cookie(&header)).await {
                Ok(Some(identity)) => break (header, identity),
                Ok(None) if service == Service::Backlog => not_recognized(service.label(), page.as_ref(), &base),
                Ok(None) if left_login(service, page.as_ref(), &base) && crate::signed_in(service, &settings.url, &header).await => {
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
        let name = crate::token_name();
        let (created, user) = crate::working_token(service, &settings.url, &cookie, slug, &name).await.map_err(Failure::Failed)?;
        let saved = self.update(|a| {
            let s = service.settings_mut(a);
            s.token = created.token.clone();
            s.token_id = created.id.clone();
        })
        .await;
        if let Err(e) = saved {
            crate::discard(service, &settings.url, &cookie, slug, &created).await;
            return Err(Failure::Failed(e));
        }
        log::info!("created a {} token for the app", service.label());
        crate::revoke_older(service, &settings.url, &cookie, slug, &settings.token_id, &created, &name).await;
        // A Backlog session does not say who it is: the new key does.
        Ok(if user.name.is_empty() { identity.name } else { user.name })
    }
}

#[cfg(test)]
mod tests;
