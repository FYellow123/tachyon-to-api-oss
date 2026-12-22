//! The routing switches, and the default model and effort the routed clients follow.

use std::time::Duration;

use tauri::{AppHandle, Manager};

use super::account::refresh_choices;
use super::{note, note_error, notify, publish, App, Routing};
use crate::clients::{codex_own, Places};
use crate::routing::{self, Client, McpClient, Router};
use crate::problem::Problem;
use crate::server;
use crate::status::{Level, LoginState, Switches};
use crate::{catalog, i18n};

const ROUTING_REFRESH: Duration = Duration::from_secs(600);
/// How often the sessions Claude Code's routing waits for are looked at.
const SESSIONS_CHECK: Duration = Duration::from_secs(3);

async fn routing_target(app: &AppHandle, url: &str) -> routing::Target {
    let state = app.state::<App>();
    let tachyon = state.proxy.tachyon();
    // Never a login here: the caller holds the routing lock, and a login can wait minutes for the
    // user (logged out, the last or the built-in list; app/account.rs refreshes after a login).
    // A model catalog/models.json marks unusable is left out of the clients' lists.
    let models: Vec<String> = tachyon.chat_model_ids_without_login().await.into_iter().filter(|m| catalog::usable(m)).collect();
    target_with(app, url, models, tachyon.model_details()).await
}

async fn target_with(app: &AppHandle, url: &str, models: Vec<String>, info: std::collections::HashMap<String, serde_json::Value>) -> routing::Target {
    let state = app.state::<App>();
    let (api_key, default_model, default_effort) = {
        let cfg = state.cfg();
        (cfg.server.api_key.clone(), cfg.models.default.clone(), cfg.effort.default.clone())
    };
    // What Codex has of its own is asked for only while it is there: it may have to be run.
    let has_codex = state.installed(Client::Codex);
    // The system is asked for the proxy: off the async threads (it can take seconds). Claude
    // Code's login is looked for in its files (on a Mac, in the keychain).
    let asked = tokio::task::spawn_blocking(move || {
        let codex = Places::for_user().filter(|_| has_codex).map(|places| codex_own(&places));
        (crate::net::for_clients(), routing::claude_own(), codex.unwrap_or_default())
    });
    let (proxy, claude, codex) = asked.await.unwrap_or_default();
    routing::Target {
        url: url.to_string(),
        key: routing::client_key(&api_key),
        api_key,
        default_model,
        default_effort,
        models,
        info,
        language: i18n::ui_language(),
        proxy,
        claude,
        codex,
    }
}

/// What the clients are told about proxies besides the routing's own keys. Called after the
/// routing or the MCP registration changed, and every 10 minutes (another network).
/// - Claude Code has the app's MCP server but is not routed: its requests to this PC still must
///   not go to a proxy (Router::apply_local). Taken back when the MCP server is not registered
///   any more; routing sets the same keys itself.
/// - Codex is routed or has the MCP server: its `.env` names the proxy the system finds
///   (Router::follow_codex_env). One that is open keeps what it started with.
/// - OpenCode is routed or has the MCP server: its background service is given the proxy the
///   system finds (Router::follow_opencode_service; app/opencode.rs restarts a running one).
pub(super) async fn keep_proxy_keys(app: &AppHandle) {
    let state = app.state::<App>();
    let routing = state.routing.lock().await;
    let Some(router) = state.router.as_ref() else { return };
    let registered = state.status().knowledge.registered.clone();
    let claude = registered.contains(&McpClient::ClaudeCode);
    let routed = router.routed();
    let ours = |client: Client| state.installed(client) && (registered.contains(&client.into()) || routed.contains(&client));
    let (codex, opencode) = (ours(Client::Codex), ours(Client::Opencode));
    let target = match routing.url().filter(|_| (claude || codex || opencode) && state.running()) {
        // The models are in none of these keys: Tachyon is not asked for them.
        Some(url) => Some(target_with(app, url, Vec::new(), Default::default()).await),
        None => None,
    };
    match target.as_ref().filter(|_| claude) {
        Some(target) => match router.apply_local(target) {
            Ok(true) => log::info!("claude reaches the MCP server without a proxy ({})", router.config_path(Client::ClaudeCode).display()),
            Ok(false) => {}
            Err(e) => log::warn!("cannot keep claude's requests to the MCP server out of a proxy: {e}"),
        },
        None => restore_failed(app, router.restore_local()),
    }
    match target.as_ref().filter(|_| codex) {
        Some(target) => match router.follow_codex_env(target) {
            Ok(true) => log::info!("codex is given the proxy {} (from its next start on)", target.proxy.proxy.as_deref().unwrap_or("(none)")),
            Ok(false) => {}
            Err(e) => log::warn!("cannot give codex the proxy: {e}"),
        },
        None => restore_failed(app, router.restore_codex_env()),
    }
    match target.as_ref().filter(|_| opencode) {
        Some(target) => match router.follow_opencode_service(target) {
            Ok(true) => log::info!("opencode's background service is given the proxy {}", target.proxy.proxy.as_deref().unwrap_or("(none)")),
            Ok(false) => {}
            Err(e) => log::warn!("cannot give opencode's background service the proxy: {e}"),
        },
        None => restore_failed(app, router.restore_opencode_service()),
    }
}

/// Route one client; the caller holds the routing lock. Claude Code is not routed while sessions
/// of it run that routing would move over to the proxy (routing/sessions.rs): that is Ok too,
/// the status says how many it waits for, and waiting_loop routes it once they have ended.
pub(super) async fn apply_routing(app: &AppHandle, routing: &Routing, client: Client) -> Result<(), Problem> {
    route(app, routing, client, false).await
}

/// `anyway`: Claude Code is routed whatever sessions of it run (see route_now).
async fn route(app: &AppHandle, routing: &Routing, client: Client, anyway: bool) -> Result<(), Problem> {
    let state = app.state::<App>();
    let router = state.router.as_ref().ok_or_else(|| Problem::new("routing.no_home"))?;
    let url = routing.url().ok_or_else(|| Problem::new("routing.not_listening"))?;
    if client == Client::ClaudeCode {
        let sessions = if anyway { 0 } else { router.sessions_in_the_way() };
        set_waiting(app, sessions);
        if sessions > 0 {
            return Ok(());
        }
    }
    let target = routing_target(app, url).await;
    // Files, and an installed Codex that is run to try its model list.
    let path = tokio::task::block_in_place(|| router.apply(client, &target))?;
    let shown = path.display().to_string();
    let own = router.keeps_its_models(client);
    let how = if own { ", and keeps its own models with its own login" } else { "" };
    let text = format!("{} is routed through the proxy{how} ({shown})", client.name());
    note(app, Level::Info, "routed", &[("client", client.id()), ("path", &shown)], text);
    Ok(())
}

pub(super) fn routing_failed(app: &AppHandle, client: Client, error: &Problem) {
    let text = format!("cannot route {}: {error}", client.name());
    note_error(app, Level::Error, "routing_failed", &[("client", client.id())], error, text);
}

pub(super) fn restore_failed(app: &AppHandle, failed: Vec<(Client, Problem)>) {
    for (client, error) in failed {
        let text = format!("could not restore the {} config: {error}", client.name());
        note_error(app, Level::Error, "restore_failed", &[("client", client.id())], &error, text);
        let words = error.text(i18n::ui_language());
        let body = i18n::t("notify.restore_failed.body", None, &[("client", client.label()), ("error", &words)]);
        notify(app, "notify.restore_failed.title", body);
    }
}

/// Claude Code's routing waits for `sessions` of its sessions to end (0: it does not wait).
fn set_waiting(app: &AppHandle, sessions: usize) {
    let waiting = (sessions > 0).then_some(sessions);
    let before = std::mem::replace(&mut app.state::<App>().status().waiting, waiting);
    match waiting {
        Some(sessions) if before.is_none() => {
            let client = Client::ClaudeCode;
            let text = format!("{} is not routed yet: {sessions} of its sessions are running, and routing would move them over to the proxy", client.name());
            note(app, Level::Info, "routing_waiting", &[("client", client.id()), ("sessions", &sessions.to_string())], text);
        }
        _ if before != waiting => publish(app),
        _ => {}
    }
}

/// The clients that are routed and keep their own models.
fn own_models(app: &AppHandle) -> Switches {
    let state = app.state::<App>();
    Switches::of(|client| state.router.as_ref().is_some_and(|router| router.keeps_its_models(client)))
}

/// Show which clients are routed right now.
pub(super) fn update_routed(app: &AppHandle) {
    let state = app.state::<App>();
    let routed = state.router.as_ref().map(Router::routed).unwrap_or_default();
    // Waiting ends with what it waits for: the switch off, the routing paused, Claude Code gone.
    let claude = Client::ClaudeCode;
    let waits = !routed.contains(&claude) && state.cfg().routing.wanted(claude) && state.installed(claude);
    {
        let own_models = own_models(app);
        let mut status = state.status();
        status.routed = Switches::of(|client| routed.contains(&client));
        status.own_models = own_models;
        if !waits {
            status.waiting = None;
        }
    }
    publish(app);
}

/// While Claude Code's routing waits for sessions to end: they are looked at every few seconds,
/// and it is routed once they have ended.
pub(super) async fn waiting_loop(app: AppHandle) {
    let state = app.state::<App>();
    let client = Client::ClaudeCode;
    loop {
        tokio::time::sleep(SESSIONS_CHECK).await;
        if !state.running() {
            return;
        }
        if state.status().waiting.is_none() {
            continue;
        }
        let routing = state.routing.lock().await;
        let wanted = state.cfg().routing.wanted(client) && state.installed(client);
        let routed = state.router.as_ref().is_some_and(|router| router.routed().contains(&client));
        if wanted && !routed && routing.ready && routing.open() && state.running()
            && let Err(e) = apply_routing(&app, &routing, client).await
        {
            routing_failed(&app, client, &e);
        }
        drop(routing);
        update_routed(&app);
    }
}

/// Route Claude Code now, with the sessions its routing waits for: they go over to the proxy
/// with it (the user's choice in the window).
pub(crate) async fn route_now(app: &AppHandle) -> Result<(), Problem> {
    let state = app.state::<App>();
    state.ensure_running()?;
    let client = Client::ClaudeCode;
    let mut routing = state.routing.lock().await;
    let wanted = state.cfg().routing.wanted(client) && state.installed(client);
    let routed = state.router.as_ref().is_some_and(|router| router.routed().contains(&client));
    if !wanted || routed || !routing.ready {
        return Ok(());
    }
    check_other_proxy(app, &mut routing).await?;
    log::info!("{} is routed with its sessions running: the user's choice", client.name());
    let result = route(app, &routing, client, true).await;
    drop(routing);
    if let Err(e) = &result {
        routing_failed(app, client, e);
    }
    update_routed(app);
    result
}

/// Rewrite the routed clients' configs (address, key, models, default model).
pub(super) async fn refresh_routing(app: &AppHandle, force: routing::Force) {
    let state = app.state::<App>();
    let routing = state.routing.lock().await;
    let (Some(router), Some(url)) = (state.router.as_ref(), routing.url()) else { return };
    if router.routed().is_empty() || !state.running() {
        return;
    }
    let target = routing_target(app, url).await;
    let updated = tokio::task::block_in_place(|| router.refresh(&target, force));
    drop(routing);
    if let Some(problem) = router.new_list_problem() {
        let client = Client::Codex;
        let text = format!("{}'s model list is not up to date: {problem}", client.name());
        note_error(app, Level::Warn, "models_kept", &[("client", client.id())], &problem, text);
    }
    if !updated.is_empty() {
        let names: Vec<&str> = updated.iter().map(|c| c.name()).collect();
        log::info!("{} config updated", names.join(" + "));
    }
    // A client's login may have come or gone (it is routed anew then).
    let own_models = own_models(app);
    let shown = state.status().own_models;
    if own_models != shown {
        update_routed(app);
    }
}

/// Every 10 minutes: the model list, so the default model choices and the routed clients'
/// model lists (OpenCode models and default, Claude Code /model rows) follow Tachyon. Claude
/// Code's login is looked for again too (routing::claude_own).
pub(super) async fn refresh_loop(app: AppHandle) {
    let state = app.state::<App>();
    loop {
        tokio::time::sleep(ROUTING_REFRESH).await;
        if !state.running() {
            return;
        }
        let tachyon = state.proxy.tachyon();
        // Only while logged in: this may log in again (a session that ran out), and a login that
        // fails leaves "login failed", not "logged out". Asked from there every ten minutes, a
        // PC nobody sits at would get the login window and its notification again and again.
        // From "login failed" it is the next request, or the user, that logs in.
        let logged_in = matches!(state.status().login, LoginState::LoggedIn { .. });
        if logged_in {
            match tachyon.models(true).await {
                Ok(models) if models.iter().any(|m| m["isAvailableForChat"].as_bool().unwrap_or(false)) => {
                    refresh_choices(&app, &tachyon).await;
                }
                Ok(_) => continue,
                Err(e) => log::warn!("model list refresh failed: {}", e.message),
            }
        }
        // Also without a new model list: the proxy the clients are told follows the network
        // (the list stays the last one that was read).
        refresh_routing(&app, routing::Force::NONE).await;
        keep_proxy_keys(&app).await;
    }
}

/// Routing would undo another Tachyon proxy's routing (and the other way round): refuse while
/// one still runs on the port that was taken; the caller holds the routing lock.
async fn check_other_proxy(app: &AppHandle, routing: &mut Routing) -> Result<(), Problem> {
    let state = app.state::<App>();
    if let Some(port) = routing.other_proxy {
        let host = state.cfg().server.host.clone();
        if server::is_tachyon_proxy(&host, port).await {
            return Err(Problem::new("routing.other_proxy").arg("port", port));
        }
        routing.other_proxy = None;
        state.status().blocked_by = None;
    }
    Ok(())
}

/// Remember a change of the [routing] switches in the settings and the status.
pub(super) fn save_switches(app: &AppHandle, change: impl FnOnce(&mut crate::config::Routing)) {
    app.state::<App>().update_cfg_at_least_here(|cfg| change(&mut cfg.routing));
}

/// The routing switch of one client: remembered in the settings and applied right away (while
/// the master switch is off or the client is not installed, only remembered).
pub(crate) async fn set_routing(app: &AppHandle, client: Client, enabled: bool) -> Result<(), Problem> {
    let state = app.state::<App>();
    state.ensure_running()?;
    let mut routing = state.routing.lock().await;
    let paused = !state.cfg().routing.enabled;
    let installed = state.installed(client);
    if enabled && !paused && installed {
        check_other_proxy(app, &mut routing).await?;
    }
    save_switches(app, |switches| switches.set_switch(client, enabled));
    let result = match (routing.ready && !paused, enabled, state.router.as_ref()) {
        (false, _, _) => Ok(()), // the startup or the master switch routes it
        (true, true, _) if !installed => Ok(()), // routed once it is installed
        (true, true, _) => apply_routing(app, &routing, client).await,
        (true, false, Some(router)) => {
            let failed = router.restore(Some(client));
            if failed.is_empty() {
                let text = format!("{} routing is off", client.name());
                note(app, Level::Info, "routing_off", &[("client", client.id())], text);
            }
            restore_failed(app, failed);
            Ok(())
        }
        (true, false, None) => Ok(()),
    };
    drop(routing);
    if let Err(e) = &result {
        routing_failed(app, client, e);
    }
    keep_proxy_keys(app).await;
    update_routed(app);
    result
}

/// The master switch: off restores every client's config but keeps their switches; on routes
/// the clients whose switch is on again.
pub(crate) async fn set_master(app: &AppHandle, enabled: bool) -> Result<(), Problem> {
    let state = app.state::<App>();
    state.ensure_running()?;
    let mut routing = state.routing.lock().await;
    let switches = state.cfg().routing.clone();
    if switches.enabled == enabled {
        return Ok(());
    }
    // A client that is not installed is routed once it is.
    let clients: Vec<Client> = Client::ALL.into_iter().filter(|&client| switches.switch(client) && state.installed(client)).collect();
    if enabled && !clients.is_empty() {
        check_other_proxy(app, &mut routing).await?;
    }
    save_switches(app, |switches| switches.enabled = enabled);
    let (key, text) = if enabled { ("routing_resumed", "routing resumed") } else { ("routing_paused", "routing paused") };
    note(app, Level::Info, key, &[], text.to_string());
    let mut failed = Vec::new();
    if routing.ready {
        if enabled {
            for client in clients {
                if let Err(e) = apply_routing(app, &routing, client).await {
                    failed.push((client, e));
                }
            }
        } else if let Some(router) = state.router.as_ref() {
            restore_failed(app, router.restore(None));
        }
    }
    drop(routing);
    for (client, e) in &failed {
        routing_failed(app, *client, e);
    }
    keep_proxy_keys(app).await;
    update_routed(app);
    match failed.into_iter().next() {
        Some((client, e)) => Err(Problem::new("routing.client").arg("client", client.name()).within(e)),
        None => Ok(()),
    }
}

/// A new default model: OpenCode's default model, and Claude Code's and Codex's new sessions,
/// follow it.
pub(crate) async fn set_default_model(app: &AppHandle, model: String) -> Result<(), Problem> {
    let state = app.state::<App>();
    let _settings = state.settings.lock().await;
    if model.trim().is_empty() {
        return Err(Problem::new("model.none"));
    }
    if state.cfg().models.default == model {
        return Ok(());
    }
    // The default effort moves onto a tier the new model takes (the one its requests would be
    // sent with anyway), and stays there: the user's choice, 2026-11-25.
    let resolved = state.status().resolved_model(&model);
    let effort = {
        let cfg = state.cfg();
        catalog::snap_effort(&resolved, &cfg.effort.default, &cfg.effort.rounding).filter(|e| *e != cfg.effort.default)
    };
    state.update_cfg(|cfg| {
        cfg.models.default.clone_from(&model);
        if let Some(effort) = effort {
            cfg.effort.default = effort.into();
        }
    })?;
    note(app, Level::Info, "default_model", &[("model", &model)], format!("default model: {model}"));
    if let Some(effort) = effort {
        let text = format!("default effort: {effort} ({resolved} does not take the one set before)");
        note(app, Level::Info, "default_effort", &[("effort", effort)], text);
    }
    refresh_routing(app, routing::Force { effort: effort.is_some(), ..routing::Force::MODEL }).await;
    Ok(())
}

/// A new default effort: the proxy's fallback, and Claude Code's and Codex's new sessions follow it.
pub(crate) async fn set_default_effort(app: &AppHandle, effort: String) -> Result<(), Problem> {
    let state = app.state::<App>();
    let _settings = state.settings.lock().await;
    let effort = effort.trim().to_uppercase();
    if !catalog::EFFORTS.contains(&effort.as_str()) {
        return Err(Problem::new("effort.unknown").arg("effort", &effort));
    }
    if state.cfg().effort.default == effort {
        return Ok(());
    }
    state.update_cfg(|cfg| cfg.effort.default.clone_from(&effort))?;
    note(app, Level::Info, "default_effort", &[("effort", &effort)], format!("default effort: {effort}"));
    refresh_routing(app, routing::Force::EFFORT).await;
    Ok(())
}
