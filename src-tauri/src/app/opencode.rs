//! OpenCode's background service after the proxy in its settings changed (routing/
//! opencode_service.rs): it reads them only when it starts, so it is ended, and the OpenCode that
//! is open starts it again. What it was doing at that moment is cut off. All of it the user's
//! choice (2026-12-17): right away, but not while no OpenCode is open (nobody would start the
//! service again, and it may be at work in the background), and not when the app takes its proxy
//! back because the routing ends or the app quits.

use std::time::Duration;

use tauri::{AppHandle, Manager};

use super::{note, note_error, notify, App};
use crate::clients::{Places, Service};
use crate::i18n;
use crate::problem::Problem;
use crate::status::Level;

/// How often it is looked at.
const CHECK_EVERY: Duration = Duration::from_secs(3);
/// How long an open OpenCode may take to start its service again.
const BACK_WITHIN: Duration = Duration::from_secs(45);

pub(super) async fn opencode_loop(app: AppHandle) {
    let state = app.state::<App>();
    let Some(places) = Places::for_user() else { return };
    // One that could not be restarted is not tried again: the user was told.
    let mut failed: Option<Service> = None;
    loop {
        tokio::time::sleep(CHECK_EVERY).await;
        if !state.running() {
            return;
        }
        let Some(router) = state.router.as_ref() else { return };
        let Some(service) = Service::registered(&places).filter(|service| router.opencode_service_outdated(service.started)) else {
            continue;
        };
        if failed.as_ref().is_some_and(|known| known.is(&service)) {
            continue;
        }
        match restart(&places, &service).await {
            Ok(false) => {} // no OpenCode is open
            Ok(true) => {
                let text = "OpenCode's background service was restarted: the proxy it uses has changed";
                note(&app, Level::Info, "opencode_restarted", &[], text.into());
            }
            Err(e) => {
                note_error(&app, Level::Error, "opencode_restart_failed", &[], &e, format!("OpenCode does not use the new proxy yet: {e}"));
                let body = i18n::t("notify.opencode_restart_failed.body", None, &[("error", &e.text(i18n::ui_language()))]);
                notify(&app, "notify.opencode_restart_failed.title", body);
                failed = Some(service);
            }
        }
    }
}

/// End the service and wait for the next one. Ok(false): it is gone already, or not in use.
async fn restart(places: &Places, service: &Service) -> Result<bool, Problem> {
    let looked_at = service.clone();
    let in_use = tokio::task::spawn_blocking(move || looked_at.in_use()).await.unwrap_or_else(|e| Err(std::io::Error::other(e)));
    if !in_use.map_err(|e| Problem::new("opencode.look").because(e))? || !service.answers().await {
        return Ok(false);
    }
    service.end().await?;
    let ended = std::time::Instant::now();
    while ended.elapsed() < BACK_WITHIN {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if let Some(next) = Service::registered(places).filter(|next| !next.is(service))
            && next.answers().await
        {
            log::info!("OpenCode's background service is back after {} ms", ended.elapsed().as_millis());
            return Ok(true);
        }
    }
    Err(Problem::new("opencode.service_gone"))
}
