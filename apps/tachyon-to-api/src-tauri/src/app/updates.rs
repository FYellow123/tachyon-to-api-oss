//! Looking for updates in the background (see update.rs).

use std::sync::atomic::Ordering;

use tauri::{AppHandle, Manager};

use super::{note, publish, request_exit, App};
use crate::problem::Problem;
use crate::status::Level;
use crate::update::{self, Outcome, UpdateState};

/// At startup and every 24 hours: look for an update and download it (see update.rs).
pub(super) async fn update_loop(app: AppHandle) {
    loop {
        if !app.state::<App>().running() {
            return;
        }
        check_update(&app).await;
        tokio::time::sleep(update::CHECK_EVERY).await;
    }
}

/// "Restart to install": quit as usual (the routing is restored, the requests in progress finish),
/// install the downloaded update behind the progress window, and start the app again.
pub(crate) fn install_update(app: &AppHandle) -> Result<(), Problem> {
    let state = app.state::<App>();
    if state.update.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
        return Err(Problem::new("update.none_downloaded"));
    }
    state.restart_after_update.store(true, Ordering::SeqCst);
    // Only the first click quits: a second request_exit means "interrupt the requests in progress".
    if state.running() {
        request_exit(app);
    }
    Ok(())
}

/// Check Bitbucket / GitHub now and download a newer version; installed when the app quits.
pub(crate) async fn check_update(app: &AppHandle) {
    let state = app.state::<App>();
    let _checking = state.update_check.lock().await;
    let sources = update::sources();
    let have = state.update.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|p| p.version().to_string());
    let set = |update: UpdateState| {
        state.status().update = update;
        publish(app);
    };
    if sources.is_empty() {
        set(have.map_or(UpdateState::Off, |version| UpdateState::Ready { version }));
        return;
    }
    set(UpdateState::Checking);
    let downloading = |version: &str| set(UpdateState::Downloading { version: version.into() });
    match update::check_and_download(app, &sources, have.as_deref(), downloading).await {
        Ok(Outcome::Latest) => {
            let checked = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
            set(UpdateState::Latest { checked });
        }
        Ok(Outcome::Unchanged) => set(UpdateState::Ready { version: have.unwrap_or_default() }),
        Ok(Outcome::Downloaded(pending)) => {
            let version = pending.version().to_string();
            *state.update.lock().unwrap_or_else(|e| e.into_inner()) = Some(*pending);
            state.status().update = UpdateState::Ready { version: version.clone() };
            let text = format!("update {version} downloaded; it is installed when the app quits");
            note(app, Level::Info, "update_ready", &[("version", &version)], text);
        }
        Err(error) => {
            log::warn!("update check failed: {error}");
            // A version downloaded earlier is still installed at quit.
            set(have.map_or(UpdateState::Failed { error }, |version| UpdateState::Ready { version }));
        }
    }
}
