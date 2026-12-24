//! The Teams messages in the app: their switch (a click on their box in the MCP page's diagram), the
//! chats the user leaves out, and reading them ahead in the background, so the list of the chats
//! opens at once and the first search does not wait.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

use super::knowledge::update_knowledge;
use super::{note, publish, App};
use crate::knowledge::{ChatList, Choice};
use crate::problem::Problem;
use crate::status::Level;

/// After the start the app has more urgent things to do.
const READ_AFTER_START: Duration = Duration::from_secs(5);
/// While macOS refuses the Teams app's data: how often to see whether the user has allowed it, and
/// for how long (a click on the box starts anew).
const ASK_AGAIN: Duration = Duration::from_secs(3);
const ASK_TIMES: usize = 200;
/// The page of the system settings with the switch for it.
const PERMISSION_PAGE: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders";

/// What is known of the Teams app and its chats, into the status. (Whether the Teams app has data
/// here may have changed: it was installed, or removed.)
pub(super) fn check_teams(app: &AppHandle) {
    let state = app.state::<App>();
    let found = state.proxy.teams.found();
    let blocked = state.proxy.teams.blocked();
    let count = state.proxy.teams.count(&state.cfg().knowledge.teams);
    let changed = {
        let teams = &mut state.status().knowledge.teams;
        let before = teams.clone();
        teams.found = found;
        teams.blocked = blocked;
        teams.chats = count.map(|(chats, _)| chats);
        teams.excluded = count.map_or(0, |(_, excluded)| excluded);
        *teams != before
    };
    if changed {
        publish(app);
    }
    if blocked {
        wait_for_permission(app);
    }
}

/// Read the chats as soon as the user has allowed it in the system settings.
fn wait_for_permission(app: &AppHandle) {
    static WAITING: AtomicBool = AtomicBool::new(false);
    if WAITING.swap(true, Ordering::Relaxed) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<App>();
        let mut allowed = false;
        for _ in 0..ASK_TIMES {
            tokio::time::sleep(ASK_AGAIN).await;
            if !state.cfg().knowledge.teams.enabled || !state.running() {
                break;
            }
            allowed = !state.proxy.teams.still_blocked();
            if allowed {
                break;
            }
        }
        WAITING.store(false, Ordering::Relaxed);
        if allowed {
            log::info!("the Teams app's data can be read now");
            read_ahead(&app).await;
        }
    });
}

/// The system settings, where the user allows the app to read the Teams app's data.
pub(crate) fn open_teams_permission(app: &AppHandle) -> Result<(), Problem> {
    app.opener().open_url(PERMISSION_PAGE, None::<&str>).map_err(|e| Problem::new("teams.no_settings").because(e))?;
    wait_for_permission(app);
    Ok(())
}

/// Read the chats while Teams is switched on.
async fn read_ahead(app: &AppHandle) {
    let state = app.state::<App>();
    let cfg = state.cfg().knowledge.teams.clone();
    if !cfg.enabled || !state.running() || !state.proxy.teams.found() {
        return;
    }
    if let Err(e) = state.proxy.teams.list(&cfg, true).await {
        log::warn!("Teams: {e}");
    }
    if !state.cfg().knowledge.teams.enabled {
        state.proxy.teams.forget(); // switched off meanwhile
    }
    check_teams(app);
}

pub(super) async fn read_teams_at_start(app: AppHandle) {
    tokio::time::sleep(READ_AFTER_START).await;
    read_ahead(&app).await;
}

pub(crate) async fn set_teams(app: &AppHandle, enabled: bool) -> Result<(), Problem> {
    let state = app.state::<App>();
    state.ensure_running()?;
    update_knowledge(app, |knowledge| knowledge.teams.enabled = enabled).await?;
    if enabled {
        note(app, Level::Info, "teams_on", &[], "the Teams messages on this computer are searched".into());
        let app = app.clone();
        tauri::async_runtime::spawn(async move { read_ahead(&app).await });
    } else {
        state.proxy.teams.forget();
        note(app, Level::Info, "teams_off", &[], "the Teams messages on this computer are not searched any more".into());
    }
    check_teams(app);
    Ok(())
}

/// Every chat there is, for the window's list; `fresh`: as they are now, not as last read.
pub(crate) async fn teams_chats(app: &AppHandle, fresh: bool) -> Result<ChatList, Problem> {
    let state = app.state::<App>();
    let cfg = state.cfg().knowledge.teams.clone();
    let list = state.proxy.teams.list(&cfg, fresh).await.map_err(|e| Problem::new("teams.unreadable").because(e))?;
    check_teams(app);
    Ok(list)
}

/// Leave chats, teams or whole kinds of chats out of the search, or take them back in.
pub(crate) async fn choose_teams(app: &AppHandle, choices: Vec<Choice>, excluded: bool) -> Result<(), Problem> {
    app.state::<App>().ensure_running()?;
    update_knowledge(app, |knowledge| {
        for choice in &choices {
            let above: Vec<&str> = choice.above.iter().map(String::as_str).collect();
            knowledge.teams.choose(&choice.level, &above, &choice.below, excluded);
        }
    })
    .await?;
    check_teams(app);
    Ok(())
}
