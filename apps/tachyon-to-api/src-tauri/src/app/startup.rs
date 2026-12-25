//! Starting: the app's state and main window, then the proxy, the login, the routing the
//! switches remember (of the clients that are installed), and the background loops.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};
use tokio_util::sync::CancellationToken;

use super::account::{login_and_prepare, tachyon_settings, webview_login};
use super::knowledge;
use super::clients::{clients_loop, found};
use super::model_data::{catalog_loop, load_catalog};
use super::opencode::opencode_loop;
use super::switches::{apply_routing, keep_proxy_keys, refresh_loop, routing_failed, update_routed, waiting_loop};
use super::updates::update_loop;
use app_desktop::window::{create_main_window, show_main};
use app_shared::config::Common;
use app_shared::running::{self, Taken};

use super::{note, note_error, notify, on_request, publish, App, Listener, Paths, Routing, RUNNING};
use crate::attachments::AttachmentStore;
use app_shared::knowledge::protocol::Command;

use crate::clients::{self, Places};
use crate::config::Config;
use crate::problem::Problem;
use crate::requests::RequestLog;
use crate::routing::{self, Client, Router};
use crate::server::{self, Proxy};
use crate::status::{Level, LoginState, Status};
use crate::tachyon::TachyonClient;
use crate::{i18n, tray, watchdog, LOG_NAME};

const PRUNE_EVERY: Duration = Duration::from_secs(24 * 3600);
const SESSIONS_SWEEP_EVERY: Duration = Duration::from_secs(30);

/// The app's state and main window (tauri's setup); the rest of the startup runs in the
/// background (see startup).
pub(crate) fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    // The logger takes every level, for the trace log; until that is switched on, the lines
    // below info are not made at all (trace.rs).
    log::set_max_level(log::LevelFilter::Info);
    let paths = app_paths(app)?;
    watchdog::spawn(&watchdog::Paths {
        routing_state: paths.routing_state.clone(),
        pool_file: paths.pool.clone(),
        holders_file: paths.holders.clone(),
        sessions_file: paths.sessions.clone(),
        originals_dir: paths.originals.clone(),
        log_file: paths.log_dir.join(format!("{LOG_NAME}.log")),
    });

    // Knowledge MCP leaves the company search to this app, which has it too. Before anything
    // is read: it writes the same settings and files (app_shared::running).
    // The key as that app has read it: this one may refuse the file for a value of its own.
    let key = Common::load(&paths.config).unwrap_or_default().server.api_key;
    let lock = paths.running.with_file_name(running::LOCK);
    let (taken, only) = tauri::async_runtime::block_on(running::take_over(&lock, &paths.running, &key));
    if let Some(only) = only {
        app.manage(only); // until the process ends
    }
    let cfg = load_settings(&paths.config);
    i18n::set_ui_language(&cfg.ui.language);
    load_catalog(&paths.model_catalog, &cfg);
    let tachyon = TachyonClient::new(tachyon_settings(&cfg, &paths), webview_login(app.handle(), &cfg))?;
    if paths.logged_out.exists() {
        tachyon.mark_signed_out();
    }
    let store = AttachmentStore::new(Some(paths.holders.clone()));
    let mut status = Status::new(i18n::ui_language(), app.package_info().version.to_string());
    status.follow(&cfg);
    let places = Places::for_user();
    for (client, found) in found(places.as_ref()) {
        status.clients.get_mut(client).found = found;
    }
    let kiro = knowledge::kiro_installed(places.as_ref());
    // Not beside a Knowledge MCP that goes on: they would write the same files.
    let library = match taken {
        Taken::Refused => Err(Problem::new("knowledge.other_app")),
        Taken::Over | Taken::NotNeeded => knowledge::start(app.handle(), &cfg, &paths, knowledge::installed(&status, kiro)),
    };
    let proxy = Proxy::new(
        tachyon,
        store,
        Arc::new(cfg.clone()),
        Some(paths.dumps.clone()),
        library.as_ref().ok().cloned(),
        Some(paths.sessions.clone()),
    );
    let handle = app.handle().clone();
    proxy.observe(Arc::new(move |record| on_request(&handle, record)));
    let router = Router::for_user(paths.routing_state.clone());
    match &router {
        // Left over from a run that could not clean up (normally the watchdog did).
        Some(router) => {
            router.restore(None);
            let claude = router.config_path(Client::ClaudeCode);
            if let Err(e) = app_shared::no_proxy::remove(&claude, &paths.data_dir.join(app_shared::no_proxy::FILE)) {
                log::warn!("cannot take back what Knowledge MCP has set in {}: {e}", claude.display());
            }
        }
        None => log::error!("no home directory: Claude Code / OpenCode cannot be routed"),
    }
    // The user logged out in an earlier run: nothing is going to log in, so the window's first
    // status says so (it lays the page out for that; "checking" first would make it jump).
    if paths.logged_out.exists() {
        status.login = LoginState::LoggedOut;
    }
    // Left over from an install that was cut short.
    clients::clean_work(&paths.downloads);
    app.manage(App {
        proxy,
        router,
        library,
        knowledge_seq: AtomicU64::new(0),
        kiro: AtomicBool::new(kiro),
        requests: RequestLog::new(paths.requests.clone()),
        paths,
        cfg_change: Mutex::new(()),
        status: Mutex::new(status),
        routing: tokio::sync::Mutex::new(Routing { bound: None, ready: false, other_proxy: None }),
        settings: tokio::sync::Mutex::new(()),
        listeners: Mutex::new(Vec::new()),
        tray: Mutex::default(),
        tray_drawing: Mutex::new(()),
        exit: AtomicU8::new(RUNNING),
        update: Mutex::new(None),
        restart_after_update: AtomicBool::new(false),
        update_check: tokio::sync::Mutex::new(()),
        measuring: tokio::sync::Mutex::new(()),
    });
    let state = app.state::<App>();
    match &state.library {
        // The window lays its page out for what the first status says.
        Ok(_) => tauri::async_runtime::block_on(state.ask_knowledge(Command::Show)),
        Err(e) => note_error(app.handle(), Level::Error, "knowledge_library", &[], e, e.to_string()),
    }
    tray::create(app.handle())?;
    let handle = app.handle().clone();
    let _ = state.proxy.on_show.set(Box::new(move || {
        show_main(&handle);
        let _ = handle.emit("show_mcp", ());
    }));
    if taken == Taken::Over {
        note(app.handle(), Level::Info, "knowledge_app_closed", &[], "Knowledge MCP has quit: this app goes on with the company search".into());
    }
    create_main_window(app.handle(), true)?;
    // An update process that started this app closes its progress window now.
    #[cfg(windows)]
    crate::update::install::started(&app.package_info().version.to_string());
    publish(app.handle());
    tauri::async_runtime::spawn(startup(app.handle().clone()));
    Ok(())
}

fn load_settings(path: &std::path::Path) -> Config {
    Config::load(path).unwrap_or_else(|e| {
        match app_shared::config::keep_unusable(path) {
            Some(kept) => log::error!("{e}; using the default settings (the file as it was: {})", kept.display()),
            None => log::error!("{e}; using the default settings"),
        }
        Config::default()
    })
}

fn app_paths(app: &tauri::App) -> tauri::Result<Paths> {
    let data_dir = app.path().app_data_dir()?;
    Ok(Paths {
        config: app.path().app_config_dir()?.join("config.toml"),
        routing_state: data_dir.join("routing-state.json"),
        pool: data_dir.join("session-pool.json"),
        section: data_dir.join("chat-section.json"),
        holders: data_dir.join("attachment-holders.json"),
        sessions: data_dir.join("chat-sessions.json"),
        dumps: data_dir.join("dumps"),
        requests: data_dir.join("requests"),
        running: data_dir.join(running::FILE),
        logged_out: data_dir.join("logged-out"),
        login_declined: data_dir.join("login-declined"),
        model_catalog: data_dir.join("model-catalog.json"),
        downloads: data_dir.join("downloads"),
        smb_index: data_dir.join("smb-index"),
        // Not with the settings: on Windows those roam with the user's profile, and these are big.
        originals: app.path().app_local_data_dir()?.join("originals"),
        log_dir: app.path().app_log_dir()?,
        data_dir,
    })
}

/// Delete the Tachyon chats kept for conversations that did not go on (server/sessions.rs).
async fn sessions_loop(app: AppHandle) {
    loop {
        tokio::time::sleep(SESSIONS_SWEEP_EVERY).await;
        app.state::<App>().proxy.sessions.sweep();
    }
}

async fn startup(app: AppHandle) {
    let state = app.state::<App>();
    // Alongside the login: newer model facts reach the routing as soon as they arrive.
    tauri::async_runtime::spawn(catalog_loop(app.clone()));
    let (host, port) = {
        let cfg = state.cfg();
        (cfg.server.host.clone(), cfg.server.port)
    };
    {
        let mut routing = state.routing.lock().await;
        if let Err(e) = listen(&app, &mut routing, &host, port).await {
            state.status().server_error = Some(e.clone());
            note_error(&app, Level::Error, "cannot_listen", &[], &e, format!("the proxy cannot start: {e}"));
            notify(&app, "notify.cannot_listen.title", e.text(i18n::ui_language()));
        }
    }

    // The company search tokens and the MCP registration (at the address just bound) need no login.
    state.ask_knowledge(Command::Run).await;

    login_and_prepare(&app, &state.proxy.tachyon()).await;

    {
        let mut routing = state.routing.lock().await;
        routing.ready = true;
        // Read now: the switches may have been flipped while logging in.
        let switches = state.cfg().routing.clone();
        if routing.open() && state.running() {
            // A client that is not installed is routed once it is (see clients.rs).
            for client in Client::ALL.into_iter().filter(|&client| switches.wanted(client) && state.installed(client)) {
                if let Err(e) = apply_routing(&app, &routing, client).await {
                    routing_failed(&app, client, &e);
                }
            }
        }
    }
    update_routed(&app);
    keep_proxy_keys(&app).await;

    tauri::async_runtime::spawn(refresh_loop(app.clone()));
    tauri::async_runtime::spawn(opencode_loop(app.clone()));
    tauri::async_runtime::spawn(waiting_loop(app.clone()));
    tauri::async_runtime::spawn(sessions_loop(app.clone()));
    tauri::async_runtime::spawn(clients_loop(app.clone()));
    tauri::async_runtime::spawn(update_loop(app.clone()));
    loop {
        let dumps = app_shared::requests::prune_dumps(&state.paths.dumps, app_shared::requests::DUMP_MAX_AGE);
        if dumps > 0 {
            log::info!("deleted {dumps} debug dump(s) older than 7 days");
        }
        let days = state.requests.prune();
        if days > 0 {
            log::info!("deleted {days} request log file(s) older than 7 days");
        }
        tokio::time::sleep(PRUNE_EVERY).await;
    }
}

/// Start a listener from `port` on (see server::bind); the routing lock is held by the caller.
pub(super) async fn listen(app: &AppHandle, routing: &mut Routing, host: &str, port: u16) -> Result<(), Problem> {
    let state = app.state::<App>();
    let bound = server::bind(host, port).await?;
    let url = routing::proxy_url(host, bound.port);
    if bound.port != port {
        let (wanted, actual) = (port.to_string(), bound.port.to_string());
        let text = format!("port {port} is in use; the proxy listens on port {} instead", bound.port);
        note(app, Level::Warn, "port_changed", &[("wanted", &wanted), ("port", &actual)], text);
    }
    routing.other_proxy = bound.other_proxy;
    if let Some(other) = bound.other_proxy {
        let text = format!("another Tachyon proxy is running on port {other}; close it before switching routing on");
        note(app, Level::Warn, "other_proxy", &[("port", &other.to_string())], text);
        notify(app, "notify.other_proxy.title", i18n::t("notify.other_proxy.body", None, &[("port", &other.to_string())]));
    }
    routing.bound = Some(super::Bound { url: url.clone(), port: bound.port });
    {
        let mut status = state.status();
        status.url = Some(url.clone());
        status.server_error = None;
        status.blocked_by = bound.other_proxy;
    }
    let listener = Listener { stop: CancellationToken::new(), done: CancellationToken::new() };
    let (router, stop, done) = (server::router(state.proxy.clone()), listener.stop.clone(), listener.done.clone());
    tauri::async_runtime::spawn(async move {
        let served = axum::serve(bound.listener, router).with_graceful_shutdown(stop.cancelled_owned()).await;
        if let Err(e) = served {
            log::error!("the proxy stopped: {e}");
        }
        done.cancel();
    });
    state.listeners.lock().unwrap_or_else(|e| e.into_inner()).push(listener);
    // (Without the search, the file is that of Knowledge MCP, which has it.)
    if state.library.is_ok() {
        running::note(&state.paths.running, running::TACHYON, &url);
    }
    note(app, Level::Info, "listening", &[("url", &url)], format!("proxy listening on {url}"));
    Ok(())
}

/// Stop accepting connections on every listener but the newest `keep` ones.
pub(super) fn stop_listeners(app: &AppHandle, keep: usize) {
    let state = app.state::<App>();
    let listeners = state.listeners.lock().unwrap_or_else(|e| e.into_inner());
    let stop = listeners.len().saturating_sub(keep);
    for listener in &listeners[..stop] {
        listener.stop.cancel();
    }
}
