//! The clients' programs: finding them (at the start, when the main window gets the focus, every
//! minute), installing and uninstalling them, and the routing that follows: a client that is not
//! installed is not routed (its switch is kept), and is routed again once it is installed.

use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

use super::knowledge::{ensure_mcp, installed, kiro_installed};
use app_shared::knowledge::protocol::Tell;
use super::switches::{apply_routing, keep_proxy_keys, restore_failed, routing_failed, save_switches, update_routed};
use super::{note, note_error, notify, publish, App, Routing};
use crate::clients::{self, Busy, Found, Kind, Places, Progress, Report};
use crate::i18n;
use crate::problem::Problem;
use crate::routing::Client;
use crate::status::Level;

const DETECT_EVERY: Duration = Duration::from_secs(60);
/// Download progress goes to the window this often at most.
const PROGRESS_EVERY: Duration = Duration::from_millis(200);

/// Look for the clients (blocking: files and the registry, a few milliseconds).
pub(super) fn found(places: Option<&Places>) -> [(Client, Found); 3] {
    Client::ALL.map(|client| {
        let found = match places {
            Some(places) => Found {
                installations: clients::detect(client, places),
                data: clients::data_paths(client, places).iter().map(|p| p.display().to_string()).collect(),
                installs: clients::installs(client),
            },
            None => Found::default(),
        };
        (client, found)
    })
}

/// Look for the clients again; one that was installed or uninstalled meanwhile is routed, or its
/// routing paused, as its switch says.
pub(crate) async fn detect_clients(app: &AppHandle) {
    let state = app.state::<App>();
    let routing = state.routing.lock().await;
    let places = Places::for_user();
    let found = found(places.as_ref());
    let changed: Vec<Client> = {
        let mut status = state.status();
        found
            .into_iter()
            .filter_map(|(client, new)| {
                let old = status.clients.get_mut(client);
                let changed = old.installed() != new.installed();
                old.found = new; // an install or uninstall in progress is not its concern
                changed.then_some(client)
            })
            .collect()
    };
    for &client in &changed {
        let installed = state.installed(client);
        log::info!("{} is {}", client.name(), if installed { "installed now" } else { "not installed any more" });
        follow_install(app, &routing, client).await;
    }
    drop(routing);
    let kiro = kiro_installed(places.as_ref());
    let kiro_changed = state.kiro.swap(kiro, Ordering::SeqCst) != kiro;
    if kiro_changed {
        log::info!("Kiro is {}", if kiro { "installed now" } else { "not installed any more" });
        state.status().knowledge.kiro = kiro;
    }
    if kiro_changed || !changed.is_empty() {
        let clients = installed(&state.status(), kiro);
        state.tell_knowledge(&Tell::Installed { clients });
    }
    if !changed.is_empty() {
        update_routed(app);
    }
    if changed.is_empty() && !kiro_changed {
        publish(app);
    } else {
        // A client (or Kiro) installed now gets the MCP server too.
        ensure_mcp(app, Vec::new()).await;
    }
}

/// Route the client if its switch wants it and it is installed; pause its routing if it is not
/// installed. The caller holds the routing lock.
async fn follow_install(app: &AppHandle, routing: &Routing, client: Client) {
    let state = app.state::<App>();
    let Some(router) = state.router.as_ref() else { return };
    // Before that, the startup routes what is wanted.
    if !routing.ready || !state.running() {
        return;
    }
    let routed = router.routed().contains(&client);
    if !state.installed(client) {
        if routed {
            let failed = router.restore(Some(client));
            if failed.is_empty() {
                let text = format!("{} is not installed: its routing is paused until it is", client.name());
                note(app, Level::Info, "routing_suspended", &[("client", client.id())], text);
            }
            restore_failed(app, failed);
        }
        return;
    }
    let wanted = state.cfg().routing.wanted(client);
    if wanted && !routed && routing.open()
        && let Err(e) = apply_routing(app, routing, client).await
    {
        routing_failed(app, client, &e);
    }
}

pub(super) async fn clients_loop(app: AppHandle) {
    let state = app.state::<App>();
    loop {
        tokio::time::sleep(DETECT_EVERY).await;
        if !state.running() {
            return;
        }
        detect_clients(&app).await;
    }
}

/// Mark the client busy; refused while it already is.
fn begin(app: &AppHandle, client: Client, busy: Busy) -> Result<(), Problem> {
    let state = app.state::<App>();
    state.ensure_running()?;
    {
        let mut status = state.status();
        let entry = status.clients.get_mut(client);
        if entry.busy.is_some() {
            return Err(Problem::new("clients.busy").arg("client", client.label()));
        }
        entry.busy = Some(busy);
        entry.error = None;
    }
    publish(app);
    Ok(())
}

fn set_busy(app: &AppHandle, client: Client, busy: Option<Busy>, error: Option<Problem>) {
    {
        let state = app.state::<App>();
        let mut status = state.status();
        let entry = status.clients.get_mut(client);
        entry.busy = busy;
        entry.error = error;
    }
    publish(app);
}

/// Sends an install's progress to the window.
struct WindowReport {
    app: AppHandle,
    client: Client,
    last: Mutex<Option<Instant>>,
}

impl Report for WindowReport {
    fn received(&self, received: u64, total: Option<u64>) {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        let done = total == Some(received);
        if !done && last.is_some_and(|at| at.elapsed() < PROGRESS_EVERY) {
            return;
        }
        *last = Some(Instant::now());
        let _ = self.app.emit("client_progress", Progress { client: self.client, received, total });
    }

    fn installing(&self) {
        set_busy(&self.app, self.client, Some(Busy::Installing), None);
    }
}

fn http(app: &AppHandle) -> Result<reqwest::Client, Problem> {
    crate::net::client()
        .user_agent(format!("tachyon-to-api/{}", app.package_info().version))
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| Problem::new("clients.http").because(e))
}

/// Install the client (`kind`: one of its `installs`; None: the usual one), then switch its
/// routing on (the user installs it to use it through Tachyon; while the master switch pauses
/// routing, only the switch is set).
pub(crate) async fn install_client(app: &AppHandle, client: Client, kind: Option<Kind>) -> Result<(), Problem> {
    let kind = clients::installs(client).into_iter().find(|can| kind.is_none_or(|kind| kind == *can));
    let kind = kind.ok_or_else(|| Problem::new("clients.not_installable").arg("client", client.label()))?;
    begin(app, client, Busy::Downloading)?;
    let state = app.state::<App>();
    let report = WindowReport { app: app.clone(), client, last: Mutex::new(None) };
    let result = match http(app) {
        Ok(http) => clients::install(client, kind, &http, &state.paths.downloads, &report).await,
        Err(e) => Err(e),
    };
    match result {
        Ok(version) => {
            set_busy(app, client, None, None);
            let text = format!("{} {version} installed", client.name());
            note(app, Level::Info, "client_installed", &[("client", client.id()), ("version", &version)], text);
            save_switches(app, |switches| switches.set_switch(client, true));
            detect_clients(app).await;
            // Also when it was found installed before (detect_clients only follows changes).
            let routing = state.routing.lock().await;
            follow_install(app, &routing, client).await;
            drop(routing);
            update_routed(app);
            // It finds the proxy it is given when it starts (Codex's `.env`).
            keep_proxy_keys(app).await;
            // Started right away, now that it is routed (the user's choice, 2026-11-12): a command
            // line in a new terminal window, a desktop app's own window. The notification says which.
            // Not while its routing waits for sessions to end: it would be one more of them.
            let waiting = client == Client::ClaudeCode && state.status().waiting.is_some();
            let launched = match Places::for_user() {
                _ if waiting => Err("its routing waits for the sessions that are running".to_string()),
                Some(places) => clients::launch(client, kind, &places),
                None => Err("no home folder".to_string()),
            };
            let started = match launched {
                Ok(what) => {
                    log::info!("started {} ({what})", client.name());
                    ".started"
                }
                Err(e) => {
                    log::warn!("{} is installed but could not be started: {e}", client.name());
                    ""
                }
            };
            // Codex: its two kinds start in different places.
            let which = if client == Client::Codex && kind == Kind::Desktop { "codex_desktop" } else { client.id() };
            let body = i18n::t(&format!("notify.installed.{which}{started}"), None, &[("version", &version)]);
            notify(app, "notify.installed.title", body);
            Ok(())
        }
        Err(e) => {
            set_busy(app, client, None, Some(e.clone()));
            let text = format!("cannot install {}: {e}", client.name());
            note_error(app, Level::Error, "client_install_failed", &[("client", client.id())], &e, text);
            let words = e.text(i18n::ui_language());
            let body = i18n::t("notify.install_failed.body", None, &[("client", client.label()), ("error", &words)]);
            notify(app, "notify.install_failed.title", body);
            detect_clients(app).await;
            Err(e)
        }
    }
}

/// Uninstall what the app can (native installs, desktop apps); with
/// `delete_data`, the client's config and history too. The switch is kept: installed again, the
/// client is routed again.
pub(crate) async fn uninstall_client(app: &AppHandle, client: Client, delete_data: bool) -> Result<(), Problem> {
    begin(app, client, Busy::Uninstalling)?;
    let state = app.state::<App>();
    let result = match Places::for_user() {
        Some(places) => {
            let installations = clients::detect(client, &places);
            if delete_data {
                // Restoring once the files are gone would bring the config file back.
                let _routing = state.routing.lock().await;
                if let Some(router) = state.router.as_ref() {
                    restore_failed(app, router.restore(Some(client)));
                }
            }
            clients::uninstall(client, &places, &installations, delete_data).await
        }
        None => Err(Problem::new("clients.no_home")),
    };
    match &result {
        Ok(()) => {
            set_busy(app, client, None, None);
            let what = if delete_data { " with its config and history" } else { "" };
            note(app, Level::Info, "client_uninstalled", &[("client", client.id())], format!("{} uninstalled{what}", client.name()));
        }
        Err(e) => {
            set_busy(app, client, None, Some(e.clone()));
            let text = format!("cannot uninstall {}: {e}", client.name());
            note_error(app, Level::Error, "client_uninstall_failed", &[("client", client.id())], e, text);
        }
    }
    detect_clients(app).await;
    // Still installed some other way (an editor extension, say): routed again if wanted.
    let routing = state.routing.lock().await;
    follow_install(app, &routing, client).await;
    drop(routing);
    update_routed(app);
    result
}
