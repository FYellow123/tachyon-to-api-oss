//! Installing a downloaded update (decisions.md "更新的安装方式", 2026-11-12): without any window
//! when the app is quit, behind the app's own progress window when the user chose "restart to
//! install".
//!
//! Windows: the NSIS installer replaces the app's exe, so the app can neither show the progress
//! nor start the new version. A copy of the exe outside the install folder does both: the update
//! process (`--install-update`). On quitting, the app writes the installer and the copy into
//! `%LOCALAPPDATA%\<identifier>\updater\`, starts the copy and exits (`hand_over`). The copy runs
//! the installer silently (`/S /UPDATE`) and holds a lock on `updater\lock` meanwhile. An app
//! started in that time sees the lock, leaves a request (`updater\show`) and exits at once, so
//! that the installer can replace its exe; the update process then shows the window, and starts
//! the new version when the installer is done.
//!
//! macOS: the updater plugin replaces the .app from inside the running app (`in_place`); to
//! restart, the app shows the same window and starts itself again.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Wry};
use tauri_plugin_updater::Update;

use app_shared::problem::Problem;

/// The first argument of the update process.
#[cfg(windows)]
pub const ARG: &str = "--install-update";
/// The progress window's label.
const WINDOW: &str = "update";
/// Logical pixels.
const WINDOW_SIZE: (f64, f64) = (420.0, 200.0);

/// What the progress window shows (UpdateStage in src/UpdateWindow.tsx).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum Stage {
    Installing,
    /// The new version is being started.
    Starting,
    /// Windows: the installer did not do its work; the window waits for the user.
    #[cfg_attr(not(windows), allow(dead_code))]
    Failed { error: Problem },
}

/// The progress window: small, centered, without a title bar, on the main window's material and
/// with the main window's look (src/UpdateWindow.tsx, which main.tsx renders instead of the app
/// when `window.__TTA_UPDATE__` is set).
pub fn progress_window<M: Manager<Wry>>(manager: &M, version: &str, lang: &str) -> tauri::Result<WebviewWindow> {
    use tauri::utils::config::WindowEffectsConfig;
    use tauri::window::Effect;

    let material = crate::window::window_material();
    let window = serde_json::json!({ "material": material, "titleBar": "system" });
    let update = serde_json::json!({ "version": version, "lang": lang, "state": Stage::Installing });
    let script = format!("window.__TTA_WINDOW__ = {window}; window.__TTA_UPDATE__ = {update};");
    let mut builder = crate::window::common(manager, WebviewWindowBuilder::new(manager, WINDOW, WebviewUrl::App("index.html".into())))
        .title(crate::about().title)
        .inner_size(WINDOW_SIZE.0, WINDOW_SIZE.1)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .closable(false)
        .decorations(false)
        .shadow(true) // Windows 11: the rounded corners and the border of a window without a title bar
        .center()
        .focused(true)
        .initialization_script(script);
    if material.is_some() {
        // As for the main window (startup.rs): each platform takes the first effect it knows.
        let effects = vec![Effect::LiquidGlassRegular, Effect::UnderWindowBackground, Effect::Mica];
        builder = builder.transparent(true).effects(WindowEffectsConfig { effects, radius: Some(16.0), ..Default::default() });
    }
    builder.build()
}

/// Tell the progress window's page what is going on. The page may not be loaded yet: the caller
/// repeats this while it waits.
pub fn show_stage(window: &WebviewWindow, stage: &Stage) {
    let stage = serde_json::to_string(stage).unwrap_or_else(|_| "null".into());
    let _ = window.eval(format!("window.__ttaUpdateStage && window.__ttaUpdateStage({stage})"));
}

/// Where the updater plugin replaces the app from inside it (macOS): install, and start the app
/// again when `restart` says so. It is read after installing, because starting the app during
/// the install sets it too (app.rs `second_start`). Compiled on Windows as well, to keep it
/// checked there.
#[cfg_attr(windows, allow(dead_code))]
pub async fn in_place(app: &AppHandle, update: Update, bytes: Vec<u8>, restart: &AtomicBool) {
    let version = update.version.clone();
    let window = if restart.load(Ordering::SeqCst) {
        progress_window(app, &version, app_shared::lang::ui_language())
            .inspect_err(|e| log::warn!("cannot show the update's progress: {e}"))
            .ok()
    } else {
        None
    };
    match tauri::async_runtime::spawn_blocking(move || update.install(&bytes)).await {
        Ok(Ok(())) => log::info!("update {version} installed"),
        Ok(Err(e)) => log::error!("cannot install update {version}: {e}"),
        Err(e) => log::error!("cannot install update {version}: {e}"),
    }
    if restart.load(Ordering::SeqCst) {
        if let Some(window) = &window {
            show_stage(window, &Stage::Starting);
        }
        log::info!("starting the app again");
        app.restart();
    }
}

#[cfg(windows)]
pub use windows::{hand_over, in_progress, main, plain, request_show, started};

#[cfg(windows)]
mod windows;
