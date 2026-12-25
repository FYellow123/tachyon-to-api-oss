//! The library at work in an app: checking the connections (at the start, after the settings
//! change, every 30 minutes), connecting (a login window, then a never-expiring token the library
//! creates and keeps in the settings, the one it made before revoked; SharePoint has none: its
//! login session is kept, engine/sharepoint.rs), the file server's index (engine/smb.rs), the Teams
//! messages (engine/teams.rs), and the MCP switch that registers the search in Claude Code, Codex,
//! OpenCode and Kiro (kept registered while it is on), each of them with a switch of its own under
//! it.
//!
//! What only the app can do (windows, the settings file, telling the user) it asks the app for
//! (`Host`, app_shared::knowledge::protocol).

mod connect;
mod sharepoint;
mod smb;
mod teams;

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use futures_util::stream::{FuturesUnordered, StreamExt};
use serde::de::DeserializeOwned;
use serde_json::Value;

use app_shared::knowledge::protocol::{Ask, Command, Event, Host, Saved, Settings, Setup, Tell};
use app_shared::knowledge::{KnowledgeStatus, Level, Link, LinkState, McpClient};

use crate::problem::Problem;
use crate::{config, Check, Library, Linked, McpRegistry, Source};

const CHECK_EVERY: Duration = Duration::from_secs(30 * 60);
/// Quiet rechecks of a system wait this long after its last check.
const RECHECK_AFTER: Duration = Duration::from_secs(60);
/// A system that cannot be reached is asked again by itself (retry_loop): first within this
/// long, then after twice as long each time, up to RETRY_MAX, until it answers.
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(60);

pub struct Engine {
    pub library: Arc<Library>,
    host: Arc<dyn Host>,
    status: Mutex<KnowledgeStatus>,
    /// Of the last status sent.
    seq: AtomicU64,
    login_wait: Mutex<Duration>,
    /// The clients that are installed.
    installed: Mutex<Vec<McpClient>>,
    /// Registers the MCP server in the clients' configs (None when there is no home directory).
    registry: Option<McpRegistry>,
    /// Serializes changes of the settings.
    changing: tokio::sync::Mutex<()>,
    /// Held while a login window is open (one at a time).
    connecting: tokio::sync::Mutex<()>,
    /// When each system was last checked (quiet rechecks wait a minute).
    checked: Mutex<HashMap<Source, Instant>>,
    /// The systems whose invalid token (SharePoint: login) the user was told of in this run (until
    /// it is accepted again).
    warned: Mutex<Vec<Linked>>,
    /// The loops of `Command::Run` were started.
    run: AtomicBool,
    quitting: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The clients of the settings and the installed ones that `status` shows.
fn follow(status: &mut KnowledgeStatus, cfg: &config::Knowledge) {
    status.follow(cfg);
    status.smb.server.clone_from(&cfg.smb.server);
}

/// What a check of `linked` is about: when it changed meanwhile, the check's answer is not about
/// what is there now (a token; for SharePoint, where it is and that it is connected).
fn checked_thing(linked: Linked, cfg: &config::Knowledge) -> String {
    match linked {
        Linked::Service(service) => service.settings(cfg).token.clone(),
        Linked::SharePoint => format!("{} {}", cfg.sharepoint.connected, cfg.sharepoint.url),
    }
}

impl Engine {
    /// Must be called within the runtime the library runs in.
    pub fn new(setup: Setup, host: Arc<dyn Host>) -> Arc<Self> {
        let registry = McpRegistry::for_user().map(|registry| match &setup.folders.originals {
            Some(originals) => registry.reading(originals.clone()),
            None => registry,
        });
        let library = Library::new(setup.settings.knowledge.clone(), setup.folders);
        Self::with(library, registry, setup.settings, setup.installed, host)
    }

    fn with(library: Arc<Library>, registry: Option<McpRegistry>, settings: Settings, installed: Vec<McpClient>, host: Arc<dyn Host>) -> Arc<Self> {
        // Left over from a run that was ended at once (normally that run, or the watchdog, did it).
        library.originals.clear();
        library.keep_dumps(settings.dumps);
        let mut status = KnowledgeStatus { kiro: installed.contains(&McpClient::Kiro), ..KnowledgeStatus::default() };
        follow(&mut status, &settings.knowledge);
        status.teams.found = library.teams.found();
        let engine = Arc::new(Self {
            library,
            host,
            status: Mutex::new(status),
            seq: AtomicU64::new(0),
            login_wait: Mutex::new(Duration::from_secs_f64(settings.login_seconds)),
            installed: Mutex::new(installed),
            registry,
            changing: tokio::sync::Mutex::new(()),
            connecting: tokio::sync::Mutex::new(()),
            checked: Mutex::default(),
            warned: Mutex::default(),
            run: AtomicBool::new(false),
            quitting: AtomicBool::new(false),
        });
        let host = engine.host.clone();
        engine.library.observe(Arc::new(move |record| host.event(Event::Record { record: Box::new(record.clone()) })));
        let (weak, runtime) = (Arc::downgrade(&engine), tokio::runtime::Handle::current());
        engine.library.observe_calls(Arc::new(move |call| {
            let Some(engine) = weak.upgrade() else { return };
            engine.host.event(Event::Call { call: call.clone() });
            // A revoked token often fails as something else (Atlassian takes it as anonymous); the
            // file server may have come into reach, or gone out of it.
            if call.failed {
                let source = call.service;
                runtime.spawn(async move {
                    match source {
                        Source::Service(service) => engine.recheck_links(&[service.into()]).await,
                        Source::SharePoint => engine.recheck_links(&[Linked::SharePoint]).await,
                        Source::Smb => engine.recheck_smb().await,
                        Source::Teams => engine.check_teams(),
                    }
                });
            }
        }));
        // A SharePoint session that is refused is made anew in a hidden window.
        engine.library.sharepoint.renew_with(sharepoint::renewal(&engine));
        engine
    }

    /// Done when this returns; never calls the host.
    pub fn tell(&self, tell: Tell) {
        match tell {
            Tell::Settings { settings } => {
                follow(&mut self.status(), &settings.knowledge);
                self.library.set_cfg(settings.knowledge);
                self.library.keep_dumps(settings.dumps);
                *lock(&self.login_wait) = Duration::from_secs_f64(settings.login_seconds);
            }
            Tell::Installed { clients } => {
                self.status().kiro = clients.contains(&McpClient::Kiro);
                *lock(&self.installed) = clients;
            }
            Tell::Trace { on } => log::set_max_level(if on { log::LevelFilter::Trace } else { log::LevelFilter::Info }),
            Tell::ClearOriginals => self.library.originals.clear(),
            Tell::Quit => {
                self.quitting.store(true, Ordering::SeqCst);
                self.library.files.stop();
            }
        }
    }

    pub async fn command(self: &Arc<Self>, command: Command) -> Result<Value, Problem> {
        let answer = |value: Result<Value, serde_json::Error>| value.map_err(Problem::error);
        match command {
            Command::Mcp { user_agent, body } => return answer(serde_json::to_value(self.library.answer(&user_agent, body.as_bytes()).await)),
            Command::TeamsChats { fresh } => return answer(serde_json::to_value(self.teams_chats(fresh).await?)),
            Command::Show => self.publish(),
            Command::Run => self.start(),
            Command::Edited { old } => self.edited(&old),
            Command::Connect { services } => self.connect(services).await?,
            Command::SetMcp { enabled } => self.set_mcp(enabled).await?,
            Command::SetMcpClient { client, enabled } => self.set_mcp_client(client, enabled).await?,
            Command::SetSmb { enabled } => self.set_smb(enabled).await?,
            Command::SetTeams { enabled } => self.set_teams(enabled).await?,
            Command::ChooseTeams { choices, excluded } => self.choose_teams(choices, excluded).await?,
            Command::AwaitTeams => self.wait_for_permission(),
            Command::Check => self.check_links(&Linked::ALL, false).await,
            Command::Recheck => {
                tokio::join!(self.recheck_links(&Linked::ALL), self.recheck_smb());
            }
            Command::Register { url, key, remove } => self.register(url.as_deref(), key.as_deref(), &remove),
            Command::LoggedOut => self.sharepoint_signed_out(),
        }
        Ok(Value::Null)
    }

    fn start(self: &Arc<Self>) {
        if !self.run.swap(true, Ordering::SeqCst) {
            tokio::spawn(self.clone().check_loop());
            tokio::spawn(self.clone().retry_loop());
            tokio::spawn(self.clone().read_teams_at_start());
        }
    }

    /// The user changed the settings: what that touches is checked anew.
    fn edited(self: &Arc<Self>, old: &config::Knowledge) {
        let new = self.library.cfg();
        // SharePoint's session is for the address it was made at, and is not kept once disconnected.
        if old.sharepoint != new.sharepoint {
            self.library.sharepoint.sign_out();
        }
        let changed = |linked: &Linked| match linked {
            Linked::Service(service) => {
                let (a, b) = (service.settings(old), service.settings(&new));
                a.url != b.url || a.token != b.token
            }
            Linked::SharePoint => old.sharepoint != new.sharepoint,
        };
        let relinked: Vec<Linked> = Linked::ALL.into_iter().filter(changed).collect();
        if !relinked.is_empty() {
            let engine = self.clone();
            tokio::spawn(async move { engine.check_links(&relinked, false).await });
        }
        if old.smb.server != new.smb.server {
            let engine = self.clone();
            tokio::spawn(async move { engine.check_smb(false).await });
        }
    }

    fn cfg(&self) -> Arc<config::Knowledge> {
        self.library.cfg()
    }

    fn status(&self) -> MutexGuard<'_, KnowledgeStatus> {
        lock(&self.status)
    }

    fn running(&self) -> bool {
        !self.quitting.load(Ordering::SeqCst)
    }

    /// For what the user asks of an app that may be quitting.
    fn ensure_running(&self) -> Result<(), Problem> {
        if self.running() { Ok(()) } else { Err(Problem::new("app.quitting")) }
    }

    /// Send the status to the app.
    fn publish(&self) {
        let (seq, status) = {
            let status = self.status();
            (self.seq.fetch_add(1, Ordering::SeqCst) + 1, status.clone())
        };
        self.host.event(Event::Status { seq, status: Box::new(status) });
    }

    /// Log `text` and add the event to "recent events" (the window words it from key + args).
    fn note(&self, level: Level, key: &str, args: &[(&str, &str)], text: String) {
        self.push_note(level, key, args, None, text);
    }

    /// `note` for an event whose text says what went wrong (`{error}`, worded by the window).
    fn note_error(&self, level: Level, key: &str, args: &[(&str, &str)], error: &Problem, text: String) {
        self.push_note(level, key, args, Some(error.clone()), text);
    }

    fn push_note(&self, level: Level, key: &str, args: &[(&str, &str)], error: Option<Problem>, text: String) {
        self.publish(); // the event tells of the status there is now
        let args: BTreeMap<String, String> = args.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
        self.host.event(Event::Note { level, key: key.into(), args, error, text });
    }

    /// Ask the app, off the runtime's own threads: it may take its time.
    async fn ask<T: DeserializeOwned>(&self, ask: Ask) -> Result<T, Problem> {
        let host = self.host.clone();
        let answer = tokio::task::spawn_blocking(move || host.ask(ask)).await.map_err(Problem::error)??;
        serde_json::from_value(answer).map_err(Problem::error)
    }

    /// Change the settings and save them; the settings page reloads them (revision).
    async fn update(&self, change: impl Fn(&mut config::Knowledge)) -> Result<(), Problem> {
        let _one = self.changing.lock().await;
        let mut base = config::Knowledge::clone(&self.cfg());
        loop {
            let mut new = base.clone();
            change(&mut new);
            match self.ask(Ask::Save { base: Box::new(base), new: Box::new(new.clone()) }).await? {
                // The app has told them already (Tell::Settings), and may have told newer ones since.
                Saved::Done => {
                    self.status().revision += 1;
                    break;
                }
                // Changed in the settings page meanwhile: the change is made to that.
                Saved::Stale { settings } => base = *settings,
            }
        }
        self.publish();
        Ok(())
    }

    /// Check the tokens of `services` (not those being connected; SharePoint: its login session, which
    /// is made anew in a hidden window when it is not accepted); `quiet`: keep showing the current
    /// state until the answer is in (no "checking"). A token found invalid is noted, and while the MCP
    /// switch is on also notified, once a run (again after it was accepted once more).
    pub(super) async fn check_links(&self, services: &[Linked], quiet: bool) {
        let cfg = self.cfg();
        let mut asked = Vec::new();
        {
            let mut status = self.status();
            let mut checked = lock(&self.checked);
            for &service in services {
                let link = status.link(service);
                if link.state == LinkState::Connecting {
                    continue;
                }
                if !service.connected(&cfg) {
                    *link = Link::default();
                } else {
                    asked.push((service, link.state));
                    checked.insert(service.into(), Instant::now());
                    if !quiet {
                        link.state = LinkState::Checking;
                        link.error = None;
                    }
                }
            }
        }
        if !quiet {
            self.publish();
        }
        let checks = asked.into_iter().map(|(linked, was)| {
            let (cfg, sharepoint) = (&cfg, &self.library.sharepoint);
            async move {
                let check = match linked {
                    Linked::Service(service) => crate::check(service, service.settings(cfg)).await,
                    Linked::SharePoint => sharepoint.check(&cfg.sharepoint).await,
                };
                (linked, was, checked_thing(linked, cfg), check)
            }
        });
        // Each answer is shown as it comes: SharePoint's may wait for a hidden window to log in again.
        let mut checks: FuturesUnordered<_> = checks.collect();
        while let Some((service, was, thing, check)) = checks.next().await {
            // The token changed meanwhile: its own check follows.
            if checked_thing(service, &self.cfg()) != thing {
                continue;
            }
            // SharePoint has a login in place of a token.
            let (kind, key) = match service {
                Linked::Service(_) => ("token", "knowledge_invalid"),
                Linked::SharePoint => ("login", "knowledge_login_invalid"),
            };
            let invalid = check == Check::Invalid;
            let accepted = matches!(check, Check::Connected(_));
            // Told already: found so before this check, or by another one that ran beside it (the
            // start checks everything, and so does the window as it comes to the front).
            let told = {
                let mut status = self.status();
                let link = status.link(service);
                if link.state == LinkState::Connecting {
                    continue;
                }
                // Said once, not at every retry (retry_loop asks again until the system answers).
                let unreachable = was == LinkState::Unreachable || link.state == LinkState::Unreachable;
                let told = was == LinkState::Invalid || link.state == LinkState::Invalid;
                *link = match check {
                    Check::Connected(identity) => {
                        if unreachable {
                            log::info!("{} can be reached again", service.label());
                        }
                        Link { state: LinkState::Connected, user: Some(identity.name), error: None }
                    }
                    Check::Invalid => Link { state: LinkState::Invalid, user: None, error: None },
                    Check::Unreachable(e) => {
                        if !unreachable {
                            log::warn!("cannot check the {} {kind}: {e}; asking again until it answers", service.label());
                        }
                        Link { state: LinkState::Unreachable, user: None, error: Some(e.beyond("knowledge.unreachable")) }
                    }
                };
                told
            };
            self.publish();
            if accepted {
                lock(&self.warned).retain(|s| *s != service);
            }
            if !invalid || told {
                continue; // fine, or known already
            }
            let text = format!("the {} {kind} is not accepted any more", service.label());
            self.note(Level::Warn, key, &[("service", service.id())], text);
            let first = self.cfg().mcp && {
                let mut warned = lock(&self.warned);
                let first = !warned.contains(&service);
                if first {
                    warned.push(service);
                }
                first
            };
            if first {
                self.host.event(Event::Invalid { service });
            }
        }
        self.publish();
    }

    /// Check again quietly, each system at most once a minute: after a search or read failed, and
    /// when the main window comes to the front.
    pub(super) async fn recheck_links(&self, services: &[Linked]) {
        let due: Vec<Linked> = {
            let checked = lock(&self.checked);
            services.iter().copied().filter(|s| checked.get(&Source::from(*s)).is_none_or(|at| at.elapsed() >= RECHECK_AFTER)).collect()
        };
        if !due.is_empty() {
            self.check_links(&due, true).await;
        }
    }

    /// The systems that could not be reached are asked again, quietly, until they answer: the
    /// corporate proxy answers 407 for a stretch now and then (often right when the app starts), and
    /// the tile would say "cannot reach" until the next check, half an hour later (2026-11-12).
    async fn retry_loop(self: Arc<Self>) {
        let mut wait = RETRY_FIRST;
        loop {
            tokio::time::sleep(wait).await;
            if !self.running() {
                return;
            }
            let unreachable: Vec<Linked> = {
                let mut status = self.status();
                Linked::ALL.iter().copied().filter(|&service| status.link(service).state == LinkState::Unreachable).collect()
            };
            if unreachable.is_empty() {
                wait = RETRY_FIRST;
                continue;
            }
            self.check_links(&unreachable, true).await;
            wait = (wait * 2).min(RETRY_MAX);
        }
    }

    /// Check the tokens and the file server and keep the MCP server registered, now and every 30
    /// minutes (which is also when the file server's index is made anew if it is a day old).
    async fn check_loop(self: Arc<Self>) {
        loop {
            tokio::join!(self.check_links(&Linked::ALL, false), self.check_smb(false));
            self.ensure_mcp(Vec::new()).await;
            self.library.originals.sweep(); // the files handed over more than a day ago
            tokio::time::sleep(CHECK_EVERY).await;
            if !self.running() {
                return;
            }
        }
    }

    /// Have the app bring the registrations up to date (`register`), and take the MCP server out
    /// of `remove`.
    async fn ensure_mcp(&self, remove: Vec<McpClient>) {
        if let Err(e) = self.ask::<Value>(Ask::Register { remove }).await {
            log::warn!("cannot bring the MCP server's registrations up to date: {e}");
        }
    }

    /// While the MCP switch is on: the MCP server is in the config of each of the clients that is
    /// installed and whose own switch is on, at the app's current address (the port may have
    /// changed) and with its API key. It is taken out of `remove`.
    fn register(&self, url: Option<&str>, key: Option<&str>, remove: &[McpClient]) {
        let Some(registry) = self.registry.as_ref() else { return };
        for &client in remove {
            match registry.unregister(client) {
                Ok(true) => log::info!("the MCP server is unregistered for {}", client.name()),
                Ok(false) => {}
                Err(e) => self.mcp_failed("unregister", client, &e),
            }
        }
        self.status().registered.retain(|client| !remove.contains(client));
        let Some(url) = url else { return self.publish() };
        let cfg = self.cfg();
        let installed = lock(&self.installed).clone();
        let mut registered = Vec::new();
        for client in McpClient::ALL.into_iter().filter(|&c| cfg.mcp && cfg.clients.get(c) && installed.contains(&c)) {
            match registry.register(client, url, key) {
                Ok(changed) => {
                    if changed {
                        log::info!("the MCP server is registered for {} at {url}/mcp", client.name());
                    }
                    registered.push(client);
                }
                Err(e) => self.mcp_failed("register", client, &e),
            }
        }
        self.status().registered = registered;
        self.publish();
    }

    fn mcp_failed(&self, action: &str, client: McpClient, error: &Problem) {
        let text = format!("cannot {action} the MCP server for {}: {error}", client.name());
        self.note_error(Level::Error, "mcp_failed", &[("client", client.id())], error, text);
    }

    /// The switch of one of the clients under the MCP switch (a click on its box in the MCP page's
    /// diagram): remembered in the settings, and applied right away while the MCP switch is on
    /// (off, or while it is not installed, only remembered).
    async fn set_mcp_client(&self, client: McpClient, enabled: bool) -> Result<(), Problem> {
        self.ensure_running()?;
        self.update(|k| k.clients.set(client, enabled)).await?;
        if !self.cfg().mcp {
            return Ok(());
        }
        self.ensure_mcp(if enabled { Vec::new() } else { vec![client] }).await;
        if !enabled {
            let text = format!("the company search is no longer offered to {}", client.name());
            self.note(Level::Info, "mcp_client_off", &[("client", client.id())], text);
        } else if self.status().registered.contains(&client) {
            let text = format!("the company search is offered to {}", client.name());
            self.note(Level::Info, "mcp_client_on", &[("client", client.id())], text);
        }
        Ok(())
    }

    /// The MCP switch: on registers the search in the installed clients whose own switch is on, off
    /// takes it out of all of them (their switches are kept).
    async fn set_mcp(self: &Arc<Self>, enabled: bool) -> Result<(), Problem> {
        self.ensure_running()?;
        self.update(|k| k.mcp = enabled).await?;
        if enabled {
            self.ensure_mcp(Vec::new()).await;
            self.note(Level::Info, "mcp_on", &[], "the company search is offered to the clients as an MCP server".into());
            // The file server is searched from now on: its index is due, maybe.
            let engine = self.clone();
            tokio::spawn(async move { engine.check_smb(true).await });
        } else {
            self.ensure_mcp(McpClient::ALL.to_vec()).await;
            self.note(Level::Info, "mcp_off", &[], "the company search is no longer offered to the clients".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
