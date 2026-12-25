//! What the desktop apps have in common around the pages they show: the main window on the system's
//! material (window.rs), the login windows (login.rs), getting over a WebView2 that failed
//! (webview.rs), the tray icon (tray.rs, promote.rs), and updates (update.rs).

pub mod login;
pub mod mcp;
pub mod process;
#[cfg(windows)]
pub mod promote;
pub mod tray;
pub mod update;
#[cfg(windows)]
mod webview;
pub mod window;

use std::sync::OnceLock;

use tauri::{AppHandle, Wry};

/// Which app this is.
pub struct About {
    /// For people: the windows' title.
    pub title: &'static str,
    /// tauri.conf.json's.
    pub identifier: &'static str,
    /// The program's name, without ".exe".
    pub program: &'static str,
    /// Its update manifests in the repository's releases/: "<manifest>-github.json" and
    /// "<manifest>-bitbucket.json" (scripts/apps.mjs).
    pub manifest: &'static str,
    /// What an update leaves in the apps' folder while it is installed: "updater" and
    /// "update-attempt", with this behind.
    pub suffix: &'static str,
    /// icons/icon.png.
    pub icon: &'static [u8],
    /// The app is not quitting.
    pub running: fn(&AppHandle) -> bool,
    /// `tauri::generate_context!()`, for the update process.
    pub context: fn() -> tauri::Context<Wry>,
}

static ABOUT: OnceLock<About> = OnceLock::new();

/// Say which app this is: first of all in `main`.
pub fn describe(about: About) {
    let _ = ABOUT.set(about);
}

pub fn about() -> &'static About {
    #[cfg(test)]
    describe(About { title: "Test", identifier: "test", program: "test", manifest: "latest", suffix: "", icon: &[], running: |_| true, context: || unreachable!() });
    ABOUT.get().expect("main says which app this is")
}

/// The apps' own crates: their lines go to the log below info too, and to that of the processes
/// beside the app.
pub fn ours(target: &str) -> bool {
    ["tachyon_to_api", "knowledge_library", "app_shared", "app_desktop"].iter().any(|name| target.starts_with(name))
}
