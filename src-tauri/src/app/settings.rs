//! Saving the settings page: applied right away (a new address, connection or language).

use std::time::Duration;

use tauri::AppHandle;
use tauri::Manager;

use super::account::replace_tachyon;
use super::knowledge::{check_links, ensure_mcp};
use super::smb::check_smb;
use super::model_data::capacities_changed;
use super::startup::{listen, stop_listeners};
use super::switches::refresh_routing;
use super::{note, note_error, App};
use crate::knowledge::Linked;
use crate::config::Config;
use crate::i18n;
use crate::routing;
use crate::problem::Problem;
use crate::status::Level;

/// Save and apply new settings right away; nothing changes when they cannot be applied.
pub(crate) async fn save_settings(app: &AppHandle, settings: Config) -> Result<(), Problem> {
    let state = app.state::<App>();
    let _settings = state.settings.lock().await;
    state.ensure_running()?;
    let old = state.cfg();
    let mut new = settings.checked().map_err(|e| Problem::new("settings.invalid").because(e))?;
    keep_own(&mut new, &old);
    if new == *old {
        return Ok(());
    }
    let moved = old.server.host != new.server.host || old.server.port != new.server.port;
    if moved {
        relisten(app, &new).await?;
    }
    // A switch may have been flipped while the new address was tried: as it is now.
    let saved = state.update_cfg(|cfg| {
        let current = std::mem::replace(cfg, new);
        keep_own(cfg, &current);
    });
    let new = match saved {
        Ok(new) => new,
        Err(e) => {
            if moved {
                // Not saved, but the proxy listens at the new address already: the routed
                // clients and the MCP entries follow it there.
                refresh_routing(app, routing::Force::NONE).await;
                ensure_mcp(app).await;
            }
            return Err(e);
        }
    };
    let (s_old, s_new) = (&old.server, &new.server);
    if new.ui.language != old.ui.language {
        i18n::set_ui_language(&new.ui.language);
    }
    state.status().language = i18n::ui_language();
    let (t_old, t_new) = (&old.tachyon, &new.tachyon);
    let tachyon_changed = t_old.base_url != t_new.base_url
        || t_old.workspace != t_new.workspace
        || t_old.timeout_seconds != t_new.timeout_seconds
        || t_old.session_pool != t_new.session_pool
        || t_old.section != t_new.section // the chats created ahead are in the old section
        || old.login != new.login;
    if tachyon_changed {
        replace_tachyon(app, &new)?;
    }
    if t_old.reuse_sessions && !t_new.reuse_sessions {
        state.proxy.sessions.clear(); // no request continues them from now on
    }
    note(app, Level::Info, "settings_saved", &[], "settings saved".into());
    if s_old != s_new || old.ui.language != new.ui.language {
        refresh_routing(app, routing::Force::NONE).await;
    }
    if old.models.capacity != new.models.capacity {
        capacities_changed(app, &new).await;
    }
    // SharePoint's session is for the address it was made at, and is not kept once disconnected.
    if old.knowledge.sharepoint != new.knowledge.sharepoint {
        state.proxy.sharepoint.sign_out();
    }
    let relinked: Vec<Linked> = Linked::ALL
        .into_iter()
        .filter(|s| match *s {
            Linked::Service(s) => {
                let (a, b) = (s.settings(&old.knowledge), s.settings(&new.knowledge));
                a.url != b.url || a.token != b.token
            }
            Linked::SharePoint => old.knowledge.sharepoint != new.knowledge.sharepoint,
        })
        .collect();
    if !relinked.is_empty() {
        let handle = app.clone();
        tauri::async_runtime::spawn(async move { check_links(&handle, &relinked, false).await });
    }
    if old.knowledge.smb.server != new.knowledge.smb.server {
        let handle = app.clone();
        tauri::async_runtime::spawn(async move { check_smb(&handle, false).await });
    }
    // The MCP entries carry the address and the API key.
    if s_old != s_new {
        ensure_mcp(app).await;
    }
    Ok(())
}

/// The settings that have commands of their own stay as they are (`current`): the switches, the
/// default model and effort. The settings page shows them but does not change them, and what it
/// sends back may be older than what they are now.
fn keep_own(new: &mut Config, current: &Config) {
    new.routing = current.routing.clone();
    new.knowledge.mcp = current.knowledge.mcp;
    new.knowledge.clients = current.knowledge.clients; // their boxes in the diagram switch them
    new.knowledge.smb.enabled = current.knowledge.smb.enabled; // its box in the diagram switches it
    new.knowledge.teams = current.knowledge.teams.clone(); // so do its box and its list of chats
    // A connect switches SharePoint on; the settings page can only disconnect it.
    new.knowledge.sharepoint.connected &= current.knowledge.sharepoint.connected;
    new.models.default.clone_from(&current.models.default);
    new.effort.default.clone_from(&current.effort.default);
}

/// Listen where the new settings say; the old listener finishes its requests.
async fn relisten(app: &AppHandle, cfg: &Config) -> Result<(), Problem> {
    let state = app.state::<App>();
    let mut routing = state.routing.lock().await;
    let old_host = state.cfg().server.host.clone();
    if old_host == cfg.server.host && routing.port() == Some(cfg.server.port) {
        return Ok(()); // already listening there (the configured port was taken before)
    }
    let count = state.listeners.lock().unwrap_or_else(|e| e.into_inner()).len();
    if old_host != cfg.server.host {
        // The same port on another host may collide with the old listener: stop it first.
        stop_listeners(app, 0);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let old_port = routing.port();
    match listen(app, &mut routing, &cfg.server.host, cfg.server.port).await {
        Ok(()) => {
            stop_listeners(app, 1);
            Ok(())
        }
        Err(e) => {
            if old_host != cfg.server.host && count > 0 {
                // Back to where it was.
                if let Some(port) = old_port
                    && let Err(again) = listen(app, &mut routing, &old_host, port).await
                {
                    routing.bound = None; // it listens nowhere now
                    {
                        let mut status = state.status();
                        status.server_error = Some(again.clone());
                        status.url = None;
                    }
                    note_error(app, Level::Error, "cannot_listen", &[], &again, format!("the proxy cannot start: {again}"));
                }
            }
            Err(e)
        }
    }
}
