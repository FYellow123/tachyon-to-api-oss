//! The file server (\\fileserver) in the app: whether it can be reached (asked when the other
//! systems' tokens are checked), its switch (a click on its box in the window's diagram), and the
//! index of its file names: made in the background, and made anew once a day while it is searched.

use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use super::knowledge::update_knowledge;
use super::{note, publish, App};
use crate::knowledge::Source;
use crate::status::{Level, SmbState};

/// An index older than this is made anew (the user's choice, 2026-11-10).
const INDEX_EVERY: Duration = Duration::from_secs(24 * 3600);
/// How often the window hears how far the walk is.
const PROGRESS_EVERY: Duration = Duration::from_secs(5);
/// Quiet rechecks wait this long after the last check.
const RECHECK_AFTER: Duration = Duration::from_secs(60);

/// The MCP switch and the file server's own are on: it is searched, so its index is kept fresh.
fn searched(state: &App) -> bool {
    let cfg = state.cfg();
    cfg.knowledge.mcp && cfg.knowledge.smb.enabled && state.running()
}

/// What the file server knows of its shares and index, into the status.
fn show(app: &AppHandle) {
    let state = app.state::<App>();
    let overview = state.proxy.files.overview();
    let mut status = state.status();
    let smb = &mut status.knowledge.smb;
    smb.shares = overview.shares;
    smb.files = overview.files;
    smb.indexed_at = overview.indexed_at;
    smb.indexing = overview.indexing;
    smb.progress = overview.progress;
    // While a walk runs, what it is measured against stays what the index held when it began
    // (each share's numbers change as its walk ends).
    if !overview.indexing || smb.total == 0 {
        smb.total = overview.entries;
    }
}

/// Ask the file server which shares the user can read (nothing is asked while it is switched
/// off), then index it if that is due. `quiet`: keep showing the current state meanwhile.
pub(crate) async fn check_smb(app: &AppHandle, quiet: bool) {
    let state = app.state::<App>();
    let cfg = state.cfg().knowledge.smb.clone();
    let before = {
        let mut status = state.status();
        let smb = &mut status.knowledge.smb;
        smb.enabled = cfg.enabled;
        smb.server.clone_from(&cfg.server);
        smb.state
    };
    if !cfg.enabled || !state.running() {
        return;
    }
    state.knowledge_checked.lock().unwrap_or_else(|e| e.into_inner()).insert(Source::Smb, Instant::now());
    if !quiet {
        state.status().knowledge.smb.state = SmbState::Checking;
        publish(app);
    }
    let found = state.proxy.files.check(&cfg.server).await;
    if !state.cfg().knowledge.smb.enabled {
        return; // switched off meanwhile
    }
    {
        let mut status = state.status();
        let smb = &mut status.knowledge.smb;
        match &found {
            Ok(_) => (smb.state, smb.error) = (SmbState::Connected, None),
            Err(e) => (smb.state, smb.error) = (SmbState::Unreachable, Some(e.clone().beyond("smb.unreachable"))),
        }
    }
    match &found {
        Ok(shares) if before != SmbState::Connected => log::info!("the file server {} is there: {shares} share(s) to read", cfg.server),
        Err(e) if before != SmbState::Unreachable => log::warn!("cannot reach the file server {}: {e}", cfg.server),
        _ => {}
    }
    show(app);
    publish(app);
    index_if_due(app);
}

/// Check again quietly, at most once a minute: after a search or read of it failed, and when the
/// main window comes to the front.
pub(crate) async fn recheck_smb(app: &AppHandle) {
    let state = app.state::<App>();
    let due = state.knowledge_checked.lock().unwrap_or_else(|e| e.into_inner()).get(&Source::Smb).is_none_or(|at| at.elapsed() >= RECHECK_AFTER);
    if due {
        check_smb(app, true).await;
    }
}

/// Start making the index when the file server is searched and a share has none, or an old one.
fn index_if_due(app: &AppHandle) {
    let state = app.state::<App>();
    let files = &state.proxy.files;
    if searched(&state) && !files.indexing() && files.due(INDEX_EVERY) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move { index(&app).await });
    }
}

/// Walk the shares and write their indexes; the window hears how far it is. Stopped when the
/// file server is not searched any more (a switch went off, the app quits).
async fn index(app: &AppHandle) {
    let state = app.state::<App>();
    let files = state.proxy.files.clone();
    let work = files.refresh();
    tokio::pin!(work);
    log::info!("indexing the file names of the file server");
    let refreshed = loop {
        tokio::select! {
            refreshed = &mut work => break refreshed,
            () = tokio::time::sleep(PROGRESS_EVERY) => {
                if !searched(&state) {
                    files.stop();
                }
                show(app);
                publish(app);
            }
        }
    };
    show(app);
    let Some(refreshed) = refreshed else {
        publish(app);
        return;
    };
    if refreshed.stopped {
        log::info!("stopped indexing the file server");
        publish(app);
        return;
    }
    for failure in &refreshed.failed {
        log::warn!("the file server's index stays as it was for {failure}");
    }
    let (files, folders, seconds) = (refreshed.totals.files, refreshed.totals.folders, refreshed.seconds);
    if files + folders == 0 {
        publish(app);
        return;
    }
    let text = format!("indexed {files} files in {folders} folders of the file server in {seconds} s");
    note(app, Level::Info, "smb_indexed", &[("files", &files.to_string())], text);
}

/// The file server's switch: on, it is searched (and asked right away); off, nothing asks it.
pub(crate) async fn set_smb(app: &AppHandle, enabled: bool) -> Result<(), crate::problem::Problem> {
    let state = app.state::<App>();
    state.ensure_running()?;
    update_knowledge(app, |knowledge| knowledge.smb.enabled = enabled).await?;
    let server = state.cfg().knowledge.smb.server.clone();
    if enabled {
        note(app, Level::Info, "smb_on", &[("server", &server)], format!("the file server {server} is searched"));
        let app = app.clone();
        tauri::async_runtime::spawn(async move { check_smb(&app, false).await });
    } else {
        state.proxy.files.stop();
        {
            let mut status = state.status();
            (status.knowledge.smb.state, status.knowledge.smb.error) = (SmbState::Unknown, None);
        }
        note(app, Level::Info, "smb_off", &[("server", &server)], format!("the file server {server} is not searched any more"));
    }
    Ok(())
}
