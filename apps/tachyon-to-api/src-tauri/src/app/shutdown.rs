//! Quitting: restore the routing, wait for the requests in progress (or interrupt them), clean
//! up in Tachyon, and install a downloaded update (starting the app again when the user chose
//! "restart to install").

use std::sync::atomic::Ordering;
use std::time::Duration;

use tauri::{AppHandle, Manager};
use app_shared::knowledge::protocol::Tell;
use tokio_util::sync::CancellationToken;

use super::startup::stop_listeners;
use super::switches::{restore_failed, update_routed};
use super::{hide_main, note, publish, App, DONE, FORCED, RUNNING, WAITING};
use crate::status::Level;
use crate::{tray, update};

/// How long quitting waits for Tachyon to delete the app's chats. Without the network every
/// deletion is retried for a minute, one after another: the app would stay for minutes, hidden.
/// The chats still listed in the files (tachyon/tabs.rs) are deleted by the watchdog or the next start.
const CLEANUP_LIMIT: Duration = Duration::from_secs(30);

/// Quit: the first request restores the routing and waits for the requests in progress; the
/// second interrupts them.
pub(crate) fn request_exit(app: &AppHandle) {
    let state = app.state::<App>();
    match state.exit.compare_exchange(RUNNING, WAITING, Ordering::SeqCst, Ordering::SeqCst) {
        Ok(_) => {
            state.tell_knowledge(&Tell::Quit);
            tauri::async_runtime::spawn(shutdown(app.clone()));
        }
        Err(WAITING) => {
            if state.exit.compare_exchange(WAITING, FORCED, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                note(app, Level::Warn, "quitting_force", &[], "quitting without waiting: interrupting the requests in progress".into());
                state.proxy.force.cancel();
            }
        }
        Err(_) => {}
    }
}

async fn shutdown(app: AppHandle) {
    let state = app.state::<App>();
    log::info!("quitting: restoring the client configs");
    {
        let _routing = state.routing.lock().await; // no switch runs meanwhile
        if let Some(router) = &state.router {
            let failed = router.restore(None); // the switches stay as they are, for the next start
            restore_failed(&app, failed);
        }
    }
    update_routed(&app);
    stop_listeners(&app, 0);
    let mut announced = false;
    loop {
        let waiting = state.proxy.in_flight();
        state.status().quitting = Some(waiting);
        publish(&app);
        if waiting > 0 && !announced {
            announced = true;
            let count = waiting.to_string();
            let text = format!("waiting for {waiting} request(s) to finish; quit again to interrupt them");
            note(&app, Level::Warn, "quitting_wait", &[("count", &count)], text);
        }
        let done: Vec<CancellationToken> =
            state.listeners.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|l| l.done.clone()).collect();
        let all_done = futures_util::future::join_all(done.iter().map(|d| d.cancelled()));
        if tokio::time::timeout(Duration::from_secs(1), all_done).await.is_ok() {
            break;
        }
    }
    hide_main(&app); // the rest takes a moment and needs no attention
    state.tell_knowledge(&Tell::ClearOriginals); // the files the MCP read tool saved: copies of company files
    super::trace::finish(&app).await; // the clients' last lines, before the trace log ends with the app
    let tachyon = state.proxy.tachyon();
    let cleanup = async {
        state.proxy.sessions.clear(); // the chats kept for conversations: close() waits for their deletion
        state.proxy.store.cleanup(&tachyon).await;
        tachyon.close().await;
        tachyon.delete_empty_section().await; // after its chats: one that still holds any stays
    };
    if tokio::time::timeout(CLEANUP_LIMIT, cleanup).await.is_err() {
        log::warn!("quitting: Tachyon did not answer in time; the watchdog or the next start deletes the chats that are left");
    }
    if let Ok(library) = &state.library {
        let library = library.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || library.stop()).await;
    }
    app_shared::running::forget(&state.paths.running, app_shared::running::TACHYON);
    state.exit.store(DONE, Ordering::SeqCst);
    let pending = state.update.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(pending) = pending {
        // On Windows the process ends as the installer starts: take the tray icon away first.
        let _ = app.remove_tray_by_id(tray::ID);
        let log_file = state.paths.log_dir.join(format!("{}.log", crate::LOG_NAME));
        update::install(&app, pending, &state.restart_after_update, &log_file).await;
    }
    app.exit(0);
}
