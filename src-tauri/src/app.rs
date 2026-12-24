//! The running app: its state, what it tells the window and the user, and the main window.
//! The flows live in the submodules: startup, account (login), switches (routing and the
//! defaults), clients (installing Claude Code / OpenCode), settings, updates, model_data
//! (catalog/models.json, measuring capacities), knowledge (Confluence / Jira / Bitbucket / Backlog
//! and the MCP switch), smb (the file server and its index), teams (the Teams
//! messages' switch and the chats left out), shutdown.

mod account;
mod knowledge;
mod clients;
mod model_data;
mod notify;
mod opencode;
mod settings;
mod shutdown;
mod smb;
mod teams;
mod startup;
mod switches;
mod trace;
mod updates;
#[cfg(windows)]
mod webview;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use tauri::{AppHandle, Manager, RunEvent, WebviewWindowBuilder, WindowEvent};
use tokio_util::sync::CancellationToken;

use crate::config::Config;
use crate::knowledge::{Linked, Source};
use crate::requests::RequestLog;
use crate::routing::{McpRegistry, Router};
use crate::server::Proxy;
use crate::problem::Problem;
use crate::status::Status;
use crate::{tray, update};

pub(crate) use account::{logout, relogin};
pub(crate) use knowledge::{check_links, connect as connect_knowledge, recheck_links, set_mcp, set_mcp_client};
pub(crate) use clients::{detect_clients, install_client, uninstall_client};
pub(crate) use model_data::{measure_capacity, Measured};
pub(crate) use notify::force_tray_update;
use notify::{note, note_error, notify, on_request, publish};
pub(crate) use settings::save_settings;
pub(crate) use shutdown::request_exit;
pub(crate) use smb::{recheck_smb, set_smb};
pub(crate) use teams::{choose_teams, open_teams_permission, set_teams, teams_chats};
pub(crate) use startup::{setup, window_material};
pub(crate) use trace::set_trace;
pub(crate) use switches::{route_now, set_default_effort, set_default_model, set_master, set_routing};
pub(crate) use updates::{check_update, install_update};

const MAIN: &str = "main";

// The app's quitting state.
const RUNNING: u8 = 0;
const WAITING: u8 = 1; // routing restored, waiting for the requests in progress
const FORCED: u8 = 2; // quit again: requests interrupted
const DONE: u8 = 3;

/// Where the app keeps its files.
pub(crate) struct Paths {
    config: PathBuf,
    /// The routing to undo (see routing.rs).
    routing_state: PathBuf,
    pool: PathBuf,
    /// The id of the app's section of Tachyon's chat list (tachyon/section.rs).
    section: PathBuf,
    holders: PathBuf,
    /// The tabs of the chats kept for conversations in progress (server/sessions.rs).
    sessions: PathBuf,
    pub(crate) dumps: PathBuf,
    requests: PathBuf,
    /// Present while the user is logged out (kept across restarts).
    logged_out: PathBuf,
    /// Present once the user closed the login window (kept across restarts): nothing asks them
    /// again, and a start logs in only when that takes no input.
    login_declined: PathBuf,
    /// The last catalog/models.json fetched from the repository (see model_data.rs).
    model_catalog: PathBuf,
    /// Installers being downloaded (emptied after each install, and at the start).
    downloads: PathBuf,
    /// The index of the file server's file names (knowledge/smb.rs).
    smb_index: PathBuf,
    /// The files the MCP `read` tool hands over as they are (knowledge/originals.rs): emptied at
    /// the start and when quitting.
    originals: PathBuf,
    pub(crate) data_dir: PathBuf,
    pub(crate) log_dir: PathBuf,
}

struct Routing {
    /// Where the proxy listens (None: it does not).
    bound: Option<Bound>,
    /// The startup has decided what to route; before that, switches only change the settings.
    ready: bool,
    /// Port of another Tachyon proxy: routing both would undo each other's routing.
    other_proxy: Option<u16>,
}

/// Where the proxy listens.
struct Bound {
    /// Its address, for the clients.
    url: String,
    /// The port actually bound (the configured one may have been taken).
    port: u16,
}

impl Routing {
    fn url(&self) -> Option<&str> {
        self.bound.as_ref().map(|bound| bound.url.as_str())
    }

    fn port(&self) -> Option<u16> {
        self.bound.as_ref().map(|bound| bound.port)
    }

    /// Clients can be routed: the proxy listens, and no other Tachyon proxy is in the way.
    fn open(&self) -> bool {
        self.bound.is_some() && self.other_proxy.is_none()
    }
}

#[derive(Default)]
struct Tray {
    /// The newest view sent to it, with its status's `seq`.
    wanted: Option<(u64, tray::View)>,
    /// The view it was last drawn with (None: draw it anew whatever it shows).
    drawn: Option<tray::View>,
}

/// A running listener of the proxy.
struct Listener {
    /// Stops accepting connections (requests in progress go on).
    stop: CancellationToken,
    /// Cancelled once it has stopped and its requests have ended.
    done: CancellationToken,
}

pub(crate) struct App {
    pub(crate) proxy: Arc<Proxy>,
    /// None when there is no home directory.
    router: Option<Router>,
    /// Registers the MCP server in the clients' configs (None when there is no home directory).
    mcp: Option<McpRegistry>,
    /// Kiro (the IDE or the CLI) is installed: it gets the MCP server too.
    kiro: AtomicBool,
    pub(crate) paths: Paths,
    /// Held while the settings are changed (update_cfg): one change at a time.
    cfg_change: Mutex<()>,
    status: Mutex<Status>,
    /// Serializes switching, refreshing and restoring the routing.
    routing: tokio::sync::Mutex<Routing>,
    /// Serializes changes of the settings.
    settings: tokio::sync::Mutex<()>,
    /// The current one last; earlier ones are finishing their requests after a port change.
    listeners: Mutex<Vec<Listener>>,
    pub(crate) requests: RequestLog,
    /// What the tray is to show, and what it shows (notify.rs).
    tray: Mutex<Tray>,
    /// Held by whoever is redrawing the tray: one at a time.
    tray_drawing: Mutex<()>,
    exit: AtomicU8,
    /// A downloaded update, installed when the app quits.
    update: Mutex<Option<update::Pending>>,
    /// The user chose "restart to install", or started the app while the update was being
    /// installed: the app is started again after the install.
    restart_after_update: AtomicBool,
    /// Serializes update checks.
    update_check: tokio::sync::Mutex<()>,
    /// Held while a capacity is being measured (one at a time).
    measuring: tokio::sync::Mutex<()>,
    /// Held while a login window of the company search is open (one at a time).
    connecting: tokio::sync::Mutex<()>,
    /// When each company search token (and the file server) was last checked (quiet rechecks
    /// wait a minute).
    knowledge_checked: Mutex<HashMap<Source, Instant>>,
    /// The systems whose invalid token (SharePoint: login) was notified in this run (until it is
    /// accepted again).
    knowledge_warned: Mutex<Vec<Linked>>,
}

impl App {
    pub(crate) fn status(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The status as it is now, to send out: with its health worked out, and newer (`seq`)
    /// than every one sent before.
    pub(crate) fn snapshot(&self) -> Status {
        let mut status = self.status();
        status.health = status.compute_health();
        status.seq += 1;
        status.clone()
    }

    /// The settings in force: the proxy's (the one place they are kept).
    pub(crate) fn cfg(&self) -> Arc<Config> {
        self.proxy.cfg()
    }

    /// Change the settings: `change` is made to a copy, which is saved and then put in force,
    /// with what the status shows of it. Err: it could not be saved, and nothing changed.
    pub(crate) fn update_cfg(&self, change: impl FnOnce(&mut Config)) -> Result<Arc<Config>, Problem> {
        self.change_cfg(change, true)
    }

    /// The same for a change that has happened already (a switch that was flipped): it is in
    /// force also when it cannot be saved (logged), and is then gone with the next start.
    pub(crate) fn update_cfg_at_least_here(&self, change: impl FnOnce(&mut Config)) -> Arc<Config> {
        self.change_cfg(change, false).expect("a change that need not be saved is made")
    }

    fn change_cfg(&self, change: impl FnOnce(&mut Config), must_save: bool) -> Result<Arc<Config>, Problem> {
        let _one_at_a_time = self.cfg_change.lock().unwrap_or_else(|e| e.into_inner());
        let mut cfg = Config::clone(&self.proxy.cfg());
        change(&mut cfg);
        if let Err(e) = cfg.save(&self.paths.config) {
            if must_save {
                return Err(Problem::new("settings.save").because(e));
            }
            log::warn!("could not save the settings to {}: {e}", self.paths.config.display());
        }
        let cfg = Arc::new(cfg);
        self.proxy.set_cfg(cfg.clone());
        self.status().follow(&cfg);
        Ok(cfg)
    }

    fn running(&self) -> bool {
        self.exit.load(Ordering::SeqCst) == RUNNING
    }

    /// For what the user asks of an app that may be quitting.
    fn ensure_running(&self) -> Result<(), Problem> {
        if self.running() { Ok(()) } else { Err(Problem::new("app.quitting")) }
    }

    /// The client is installed in some way (as last found): only then is it routed.
    fn installed(&self, client: crate::routing::Client) -> bool {
        self.status().clients.get(client).installed()
    }
}

/// The app was started while it runs (the single-instance plugin): show its window. At the very
/// end of quitting there is none to show, and an update may be being installed: ask for the app
/// to be started again after it.
pub(crate) fn second_start(app: &AppHandle) {
    match app.try_state::<App>() {
        Some(state) if state.exit.load(Ordering::SeqCst) == DONE => {
            state.restart_after_update.store(true, Ordering::SeqCst);
            #[cfg(windows)]
            update::install::request_show();
        }
        _ => show_main(app),
    }
}

pub(crate) fn show_main(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
        let _ = app.run_on_main_thread(set_dock_icon); // the Dock makes a new tile for it
    }
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// The icon in the Dock and in Cmd+Tab of a program run outside an app bundle (RustRover, cargo
/// run), which gets a generic icon otherwise. In a bundle the system shows the bundle's icon, the
/// same picture in the shape and the light it gives every icon. Main thread only.
#[cfg(target_os = "macos")]
fn set_dock_icon() {
    use objc2::{class, msg_send, runtime::AnyObject};
    const ICON: &[u8] = include_bytes!("../icons/icon.png");
    if std::env::current_exe().is_ok_and(|exe| exe.to_string_lossy().contains(".app/Contents/MacOS/")) {
        return;
    }
    // SAFETY: AppKit's documented messages with the argument types they take, on the main thread;
    // NSData copies the bytes, and the one reference this function owns (`alloc`) is released.
    unsafe {
        let bytes = ICON.as_ptr().cast::<std::ffi::c_void>();
        let data: *mut AnyObject = msg_send![class!(NSData), dataWithBytes: bytes, length: ICON.len()];
        let image: *mut AnyObject = msg_send![class!(NSImage), alloc];
        let image: *mut AnyObject = msg_send![image, initWithData: data];
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, setApplicationIconImage: image];
        let _: () = msg_send![image, release]; // the application keeps its own reference
    }
}

/// Closing the main window only hides it: the app stays in the tray.
fn hide_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.hide();
    }
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
}

/// Debug builds only: TACHYON_DEVTOOLS_PORT=9222 opens the WebView2 DevTools protocol on that
/// port, for scripted checks of the window. Every window of the WebView2 profile needs the same
/// browser arguments, so the login windows use this too.
pub(crate) fn devtools<'a, R: tauri::Runtime, M: Manager<R>>(builder: WebviewWindowBuilder<'a, R, M>) -> WebviewWindowBuilder<'a, R, M> {
    match std::env::var("TACHYON_DEVTOOLS_PORT") {
        Ok(port) if cfg!(debug_assertions) => builder.additional_browser_args(&format!(
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --remote-debugging-port={port}"
        )),
        _ => builder,
    }
}

/// A login window offers to save the password and fills it in next time: WebView2's own password
/// manager (off by default in WebView2; the user chose it, 2026-11-05). The passwords stay in the
/// app's WebView2 profile, encrypted by WebView2; the app never sees them. Windows only.
///
/// The setting applies from the next navigation: open the window on about:blank, call this, then
/// navigate (both go through the event loop in order).
pub(crate) fn offer_saved_passwords(window: &tauri::WebviewWindow) {
    #[cfg(windows)]
    {
        let scheduled = window.with_webview(|webview| {
            use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings4;
            use windows_core::Interface;
            // SAFETY: COM calls on the window's own thread, where with_webview runs this.
            let applied = unsafe {
                webview.controller().CoreWebView2().and_then(|core| core.Settings()).and_then(|settings| {
                    let settings = settings.cast::<ICoreWebView2Settings4>()?;
                    settings.SetIsPasswordAutosaveEnabled(true)?;
                    settings.SetIsGeneralAutofillEnabled(true)
                })
            };
            if let Err(e) = applied {
                log::warn!("cannot turn on saved passwords in the login window: {e}");
            }
        });
        if let Err(e) = scheduled {
            log::warn!("cannot turn on saved passwords in the login window: {e}");
        }
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// A failing WebView2 process of `window` is logged from now on, and the main window recovers
/// from it (app/webview.rs). Windows only.
pub(crate) fn watch_webview(window: &tauri::WebviewWindow) {
    #[cfg(windows)]
    webview::watch(window);
    #[cfg(not(windows))]
    let _ = window;
}

/// The main window is being made anew after its WebView2 failed: the app has no window for a
/// moment, which is not the user quitting.
fn rebuilding_main() -> bool {
    #[cfg(windows)]
    return webview::rebuilding();
    #[cfg(not(windows))]
    false
}

/// Where a login window starts, before offer_saved_passwords and the real page.
pub(crate) fn blank_page() -> tauri::WebviewUrl {
    tauri::WebviewUrl::External("about:blank".parse().expect("about:blank is a URL"))
}

/// The app's events: quitting (also Cmd+Q on macOS), and closing or reopening the main window.
pub(crate) fn on_run_event(app: &AppHandle, event: RunEvent) {
    match event {
        // E.g. Cmd+Q on macOS. Hidden windows keep the app alive otherwise.
        RunEvent::ExitRequested { api, .. } => {
            if app.state::<App>().exit.load(Ordering::SeqCst) != DONE {
                api.prevent_exit();
                if !rebuilding_main() {
                    request_exit(app);
                }
            }
        }
        RunEvent::WindowEvent { label, event: WindowEvent::CloseRequested { api, .. }, .. } if label == MAIN => {
            api.prevent_close();
            hide_main(app);
        }
        // Back from installing or uninstalling a client elsewhere, say.
        // And to see whether the company search tokens still work.
        RunEvent::WindowEvent { label, event: WindowEvent::Focused(true), .. } if label == MAIN => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::join!(detect_clients(&app), recheck_links(&app, &Linked::ALL), recheck_smb(&app));
            });
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_main(app), // the Dock icon was clicked
        // Ending without quitting: when Windows ends the session (shut down, sign out, restart),
        // tao exits right after this event, and the watchdog is ended too. Put the client configs
        // back now; the Tachyon chats are left to the next start.
        RunEvent::Exit => {
            if let Some(state) = app.try_state::<App>()
                && state.exit.load(Ordering::SeqCst) != DONE
            {
                if let Some(router) = &state.router {
                    log::info!("the app is being ended without quitting (Windows is shutting down?): restoring the client configs");
                    router.restore(None);
                }
                state.proxy.originals.clear(); // the copies of company files do not stay either
            }
        }
        _ => {}
    }
}
