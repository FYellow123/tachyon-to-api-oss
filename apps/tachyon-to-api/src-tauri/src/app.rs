//! The running app: its state, what it tells the window and the user, and the main window.
//! The flows live in the submodules: startup, account (login), switches (routing and the
//! defaults), clients (installing Claude Code / OpenCode), settings, updates, model_data
//! (catalog/models.json, measuring capacities), knowledge (the company search, in a DLL: what it
//! asks the app for), shutdown.

mod account;
mod knowledge;
mod clients;
mod model_data;
mod notify;
mod opencode;
mod settings;
mod shutdown;
mod startup;
mod switches;
mod trace;
mod updates;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use tauri::{AppHandle, Manager, RunEvent, WindowEvent};
use app_shared::knowledge::protocol::{Command, Tell};
use app_shared::knowledge::remote::Remote;
use tokio_util::sync::CancellationToken;

use crate::config::Config;
use crate::requests::RequestLog;
use crate::routing::Router;
use crate::server::Proxy;
use crate::problem::Problem;
use crate::status::Status;
use crate::{tray, update};

pub(crate) use account::{logout, relogin};
pub(crate) use knowledge::{library_settings, open_teams_permission};
pub(crate) use clients::{detect_clients, install_client, uninstall_client};
pub(crate) use model_data::{measure_capacity, Measured};
pub(crate) use notify::force_tray_update;
use notify::{note, note_error, notify, on_request, publish};
pub(crate) use settings::save_settings;
pub(crate) use shutdown::request_exit;
pub(crate) use startup::setup;
use app_desktop::window::{hide_main, rebuilding_main, show_main, MAIN};
pub(crate) use trace::set_trace;
pub(crate) use switches::{route_now, set_default_effort, set_default_model, set_master, set_routing};
pub(crate) use updates::{check_update, install_update};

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
    /// Which of the two apps with the company search runs (app_shared::running).
    running: PathBuf,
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
    /// The company search (a DLL); Err: why it could not be loaded.
    library: Result<Arc<Remote>, Problem>,
    /// Of the newest status the library sent.
    knowledge_seq: AtomicU64,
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

pub(crate) fn is_running(app: &AppHandle) -> bool {
    app.try_state::<App>().is_none_or(|state| state.running())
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
                let state = app.state::<App>();
                tokio::join!(detect_clients(&app), state.ask_knowledge(Command::Recheck));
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
                state.tell_knowledge(&Tell::ClearOriginals); // the copies of company files do not stay either
            }
        }
        _ => {}
    }
}
