//! Confluence, Jira, Bitbucket, Backlog and SharePoint in the app: checking the tokens (at the
//! start, after the settings change, every 30 minutes), connecting (a login window, then a
//! never-expiring token the app creates and keeps in config.toml, the one it made before revoked;
//! SharePoint has none: its login session is kept, sharepoint.rs), and the MCP switch that
//! registers the search in Claude Code, OpenCode and Kiro (kept registered while it is on), each
//! of them with a switch of its own under it.

mod connect;
mod sharepoint;

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use futures_util::stream::{FuturesUnordered, StreamExt};
use tauri::{AppHandle, Manager};

use super::smb::check_smb;
use super::switches::keep_proxy_keys;
use super::{note, note_error, notify, publish, App};
use crate::knowledge::{self, Check, Linked, Source};
use crate::config;
use crate::i18n;
use crate::problem::Problem;
use crate::routing::McpClient;
use crate::status::{Level, Link, LinkState};

const CHECK_EVERY: Duration = Duration::from_secs(30 * 60);
/// Quiet rechecks of a token (recheck_links) wait this long after its last check.
const RECHECK_AFTER: Duration = Duration::from_secs(60);
/// A system that cannot be reached is asked again by itself (retry_loop): first within this
/// long, then after twice as long each time, up to RETRY_MAX, until it answers.
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(60);

pub(crate) use connect::connect;
pub(crate) use sharepoint::{renewal as sharepoint_renewal, signed_out as sharepoint_signed_out};

/// What a check of `linked` is about: when it changed meanwhile, the check's answer is not about
/// what is there now (a token; for SharePoint, where it is and that it is connected).
fn checked_thing(linked: Linked, cfg: &config::Knowledge) -> String {
    match linked {
        Linked::Service(service) => service.settings(cfg).token.clone(),
        Linked::SharePoint => format!("{} {}", cfg.sharepoint.connected, cfg.sharepoint.url),
    }
}

/// Check the tokens of `services` (not those being connected; SharePoint: its login session, which
/// is made anew in a hidden window when it is not accepted); `quiet`: keep showing the current
/// state until the answer is in (no "checking"). A token found invalid is noted, and while the MCP
/// switch is on also notified, once a run (again after it was accepted once more).
pub(crate) async fn check_links(app: &AppHandle, services: &[Linked], quiet: bool) {
    let state = app.state::<App>();
    let cfg = state.cfg().knowledge.clone();
    let mut asked = Vec::new();
    {
        let mut status = state.status();
        let mut checked = state.knowledge_checked.lock().unwrap_or_else(|e| e.into_inner());
        for &service in services {
            let link = status.knowledge.link(service);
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
        publish(app);
    }
    let checks = asked.into_iter().map(|(linked, was)| {
        let (cfg, sharepoint) = (&cfg, &state.proxy.sharepoint);
        async move {
            let check = match linked {
                Linked::Service(service) => knowledge::check(service, service.settings(cfg)).await,
                Linked::SharePoint => sharepoint.check(&cfg.sharepoint).await,
            };
            (linked, was, checked_thing(linked, cfg), check)
        }
    });
    // Each answer is shown as it comes: SharePoint's may wait for a hidden window to log in again.
    let mut checks: FuturesUnordered<_> = checks.collect();
    while let Some((service, was, thing, check)) = checks.next().await {
        // The token changed meanwhile: its own check follows.
        if checked_thing(service, &state.cfg().knowledge) != thing {
            continue;
        }
        // SharePoint has a login in place of a token.
        let (kind, key, message) = match service {
            Linked::Service(_) => ("token", "knowledge_invalid", "notify.knowledge.invalid"),
            Linked::SharePoint => ("login", "knowledge_login_invalid", "notify.knowledge.login_invalid"),
        };
        let invalid = check == Check::Invalid;
        let accepted = matches!(check, Check::Connected(_));
        {
            let mut status = state.status();
            let link = status.knowledge.link(service);
            if link.state == LinkState::Connecting {
                continue;
            }
            // Said once, not at every retry (retry_loop asks again until the system answers).
            let unreachable = was == LinkState::Unreachable;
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
        }
        publish(app);
        if accepted {
            state.knowledge_warned.lock().unwrap_or_else(|e| e.into_inner()).retain(|s| *s != service);
        }
        if !invalid || was == LinkState::Invalid {
            continue; // fine, or known already
        }
        let text = format!("the {} {kind} is not accepted any more", service.label());
        note(app, Level::Warn, key, &[("service", service.id())], text);
        let first = state.cfg().knowledge.mcp && {
            let mut warned = state.knowledge_warned.lock().unwrap_or_else(|e| e.into_inner());
            let first = !warned.contains(&service);
            if first {
                warned.push(service);
            }
            first
        };
        if first {
            notify(app, "notify.knowledge.title", i18n::t(message, None, &[("service", service.label())]));
        }
    }
    publish(app);
}

/// Check again quietly, each system at most once a minute: after a search or read failed, and
/// when the main window comes to the front.
pub(crate) async fn recheck_links(app: &AppHandle, services: &[Linked]) {
    let state = app.state::<App>();
    let due: Vec<Linked> = {
        let checked = state.knowledge_checked.lock().unwrap_or_else(|e| e.into_inner());
        services.iter().copied().filter(|s| checked.get(&Source::from(*s)).is_none_or(|at| at.elapsed() >= RECHECK_AFTER)).collect()
    };
    if !due.is_empty() {
        check_links(app, &due, true).await;
    }
}

/// The systems that could not be reached are asked again, quietly, until they answer: the
/// corporate proxy answers 407 for a stretch now and then (often right when the app starts), and
/// the tile would say "cannot reach" until the next check, half an hour later (2026-11-12).
pub(super) async fn retry_loop(app: AppHandle) {
    let state = app.state::<App>();
    let mut wait = RETRY_FIRST;
    loop {
        tokio::time::sleep(wait).await;
        if !state.running() {
            return;
        }
        let unreachable: Vec<Linked> = {
            let mut status = state.status();
            Linked::ALL.iter().copied().filter(|&service| status.knowledge.link(service).state == LinkState::Unreachable).collect()
        };
        if unreachable.is_empty() {
            wait = RETRY_FIRST;
            continue;
        }
        check_links(&app, &unreachable, true).await;
        wait = (wait * 2).min(RETRY_MAX);
    }
}

/// Check the tokens and the file server and keep the MCP server registered, now and every 30
/// minutes (which is also when the file server's index is made anew if it is a day old).
pub(super) async fn knowledge_loop(app: AppHandle) {
    let state = app.state::<App>();
    loop {
        tokio::join!(check_links(&app, &Linked::ALL, false), check_smb(&app, false));
        ensure_mcp(&app).await;
        state.proxy.originals.sweep(); // the files handed over more than a day ago
        tokio::time::sleep(CHECK_EVERY).await;
        if !state.running() {
            return;
        }
    }
}

/// While the MCP switch is on: the MCP server is in the config of each of Claude Code, OpenCode and
/// Kiro that is installed and whose own switch is on, at the proxy's current address (the port may
/// have changed) and with its API key.
pub(super) async fn ensure_mcp(app: &AppHandle) {
    let state = app.state::<App>();
    let Some(registry) = state.mcp.as_ref() else { return };
    let routing = state.routing.lock().await;
    let Some(url) = routing.url().map(str::to_string) else { return };
    let cfg = state.cfg().clone();
    let mut registered = Vec::new();
    if cfg.knowledge.mcp {
        let key = (!cfg.server.api_key.is_empty()).then_some(cfg.server.api_key.as_str());
        for client in McpClient::ALL.into_iter().filter(|&c| cfg.knowledge.clients.get(c) && mcp_installed(&state, c)) {
            match registry.register(client, &url, key) {
                Ok(changed) => {
                    if changed {
                        log::info!("the MCP server is registered for {} at {url}/mcp", client.name());
                    }
                    registered.push(client);
                }
                Err(e) => mcp_failed(app, "register", client, &e),
            }
        }
    }
    drop(routing);
    state.status().knowledge.registered = registered;
    keep_proxy_keys(app).await;
    publish(app);
}

/// Installed in some way (as last found): only then is the MCP server registered in it.
fn mcp_installed(state: &App, client: McpClient) -> bool {
    match client.client() {
        Some(client) => state.installed(client),
        None => state.kiro.load(Ordering::SeqCst),
    }
}

fn mcp_failed(app: &AppHandle, action: &str, client: McpClient, error: &Problem) {
    let text = format!("cannot {action} the MCP server for {}: {error}", client.name());
    note_error(app, Level::Error, "mcp_failed", &[("client", client.id())], error, text);
}

/// Take the MCP server out of `clients`' configs; the caller holds the routing lock.
fn unregister_mcp(app: &AppHandle, clients: &[McpClient]) {
    let state = app.state::<App>();
    let Some(registry) = state.mcp.as_ref() else { return };
    for &client in clients {
        match registry.unregister(client) {
            Ok(true) => log::info!("the MCP server is unregistered for {}", client.name()),
            Ok(false) => {}
            Err(e) => mcp_failed(app, "unregister", client, &e),
        }
    }
}

/// The switch of one of Claude Code, OpenCode and Kiro under the MCP switch (a click on its box in
/// the MCP page's diagram): remembered in the settings, and applied right away while the MCP
/// switch is on (off, or while it is not installed, only remembered).
pub(crate) async fn set_mcp_client(app: &AppHandle, client: McpClient, enabled: bool) -> Result<(), Problem> {
    let state = app.state::<App>();
    state.ensure_running()?;
    update_knowledge(app, |k| k.clients.set(client, enabled)).await?;
    if !state.cfg().knowledge.mcp {
        return Ok(());
    }
    if enabled {
        ensure_mcp(app).await;
        if state.status().knowledge.registered.contains(&client) {
            let text = format!("the company search is offered to {}", client.name());
            note(app, Level::Info, "mcp_client_on", &[("client", client.id())], text);
        }
        return Ok(());
    }
    {
        let _routing = state.routing.lock().await;
        unregister_mcp(app, &[client]);
    }
    state.status().knowledge.registered.retain(|c| *c != client);
    keep_proxy_keys(app).await;
    let text = format!("the company search is no longer offered to {}", client.name());
    note(app, Level::Info, "mcp_client_off", &[("client", client.id())], text);
    Ok(())
}

/// The MCP switch: on registers the search in the installed ones of Claude Code, OpenCode and Kiro
/// whose own switch is on, off takes it out of all of them (their switches are kept).
pub(crate) async fn set_mcp(app: &AppHandle, enabled: bool) -> Result<(), Problem> {
    let state = app.state::<App>();
    state.ensure_running()?;
    update_knowledge(app, |a| a.mcp = enabled).await?;
    if enabled {
        ensure_mcp(app).await;
        note(app, Level::Info, "mcp_on", &[], "the company search is offered to the clients as an MCP server".into());
        // The file server is searched from now on: its index is due, maybe.
        let handle = app.clone();
        tauri::async_runtime::spawn(async move { check_smb(&handle, true).await });
        return Ok(());
    }
    {
        let _routing = state.routing.lock().await;
        unregister_mcp(app, &McpClient::ALL);
    }
    state.status().knowledge.registered.clear();
    keep_proxy_keys(app).await;
    note(app, Level::Info, "mcp_off", &[], "the company search is no longer offered to the clients".into());
    Ok(())
}

/// Change [knowledge] and save it; the settings page reloads it (revision).
pub(super) async fn update_knowledge(app: &AppHandle, change: impl FnOnce(&mut config::Knowledge)) -> Result<(), Problem> {
    let state = app.state::<App>();
    let _settings = state.settings.lock().await;
    state.update_cfg(|cfg| change(&mut cfg.knowledge))?;
    state.status().knowledge.revision += 1;
    publish(app);
    Ok(())
}
