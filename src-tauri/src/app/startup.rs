//! Starting: the app's state and main window, then the proxy, the login, the routing the
//! switches remember (of the clients that are installed), and the background loops.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::utils::config::WindowEffectsConfig;
use tauri::window::Effect;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tokio_util::sync::CancellationToken;

use super::account::{login_and_prepare, tachyon_settings, webview_login};
use super::knowledge::{knowledge_loop, recheck_links, retry_loop, sharepoint_renewal};
use super::smb::recheck_smb;
use super::teams::{check_teams, read_teams_at_start};
use super::clients::{clients_loop, found};
use super::model_data::{catalog_loop, load_catalog};
use super::opencode::opencode_loop;
use super::switches::{apply_routing, keep_proxy_keys, refresh_loop, routing_failed, update_routed, waiting_loop};
use super::updates::update_loop;
use super::{devtools, note, note_error, notify, on_request, publish, App, Listener, Paths, Routing, MAIN, RUNNING};
use crate::attachments::AttachmentStore;
use crate::clients::{self, Places};
use crate::config::Config;
use crate::knowledge::{Linked, Source};
use crate::problem::Problem;
use crate::requests::RequestLog;
use crate::routing::{self, Client, McpRegistry, Router};
use crate::server::{self, Proxy};
use crate::status::{Level, LoginState, Status};
use crate::tachyon::TachyonClient;
use crate::{i18n, tray, watchdog, LOG_NAME};

/// The main window's size in logical pixels: wanted at first, and the smallest allowed.
const WANTED_WINDOW: (f64, f64) = (1200.0, 800.0);
const MIN_WINDOW: (f64, f64) = (760.0, 520.0);
/// macOS: the radius of the main window's corners. The glass, the page, the navigation panel
/// (glass.css: margin 8 + radius 18) and the close button all curve around one point, (26, 26)
/// from the window's corner. The system's 16 leaves no room for a panel inside it.
const WINDOW_RADIUS: f64 = 26.0;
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

    let cfg = Config::load(&paths.config).unwrap_or_else(|e| {
        // The next setting that changes writes the defaults over the file: what it holds (the
        // tokens, the API key) is kept beside it.
        let kept = paths.config.with_extension("toml.invalid");
        match std::fs::copy(&paths.config, &kept) {
            Ok(_) => log::error!("{e}; using the default settings (the file as it was: {})", kept.display()),
            Err(_) => log::error!("{e}; using the default settings"),
        }
        Config::default()
    });
    i18n::set_ui_language(&cfg.ui.language);
    load_catalog(&paths.model_catalog, &cfg);
    let tachyon = TachyonClient::new(tachyon_settings(&cfg, &paths), webview_login(app.handle(), &cfg))?;
    if paths.logged_out.exists() {
        tachyon.mark_signed_out();
    }
    let store = AttachmentStore::new(Some(paths.holders.clone()));
    let proxy = Proxy::new(
        tachyon,
        store,
        Arc::new(cfg.clone()),
        Some(paths.dumps.clone()),
        Some(paths.smb_index.clone()),
        Some(paths.originals.clone()),
        Some(paths.sessions.clone()),
    );
    // Left over from a run that was ended at once (normally that run, or the watchdog, did it).
    proxy.originals.clear();
    let handle = app.handle().clone();
    proxy.observe(Arc::new(move |record| on_request(&handle, record)));
    let handle = app.handle().clone();
    proxy.observe_calls(Arc::new(move |call| {
        let _ = handle.emit("knowledge_call", call);
        // A revoked token often fails as something else (Atlassian takes it as anonymous); the
        // file server may have come into reach, or gone out of it.
        if call.failed {
            let (handle, source) = (handle.clone(), call.service);
            tauri::async_runtime::spawn(async move {
                match source {
                    Source::Service(service) => recheck_links(&handle, &[service.into()]).await,
                    Source::SharePoint => recheck_links(&handle, &[Linked::SharePoint]).await,
                    Source::Smb => recheck_smb(&handle).await,
                    Source::Teams => check_teams(&handle),
                }
            });
        }
    }));
    let router = Router::for_user(paths.routing_state.clone());
    match &router {
        // Left over from a run that could not clean up (normally the watchdog did).
        Some(router) => {
            router.restore(None);
        }
        None => log::error!("no home directory: Claude Code / OpenCode cannot be routed"),
    }
    let mut status = Status::new(i18n::ui_language(), app.package_info().version.to_string());
    status.follow(&cfg);
    // The user logged out in an earlier run: nothing is going to log in, so the window's first
    // status says so (it lays the page out for that; "checking" first would make it jump).
    if paths.logged_out.exists() {
        status.login = LoginState::LoggedOut;
    }
    status.knowledge.smb.server.clone_from(&cfg.knowledge.smb.server);
    status.knowledge.teams.found = proxy.teams.found();
    let places = Places::for_user();
    for (client, found) in found(places.as_ref()) {
        status.clients.get_mut(client).found = found;
    }
    let kiro = places.as_ref().is_some_and(clients::kiro_installed);
    status.knowledge.kiro = kiro;
    // Left over from an install that was cut short.
    clients::clean_work(&paths.downloads);
    app.manage(App {
        proxy,
        router,
        mcp: McpRegistry::for_user().map(|registry| registry.reading(paths.originals.clone())),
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
        connecting: tokio::sync::Mutex::new(()),
        knowledge_checked: Mutex::new(HashMap::new()),
        knowledge_warned: Mutex::new(Vec::new()),
    });
    // A SharePoint session that is refused is made anew in a hidden window.
    app.state::<App>().proxy.sharepoint.renew_with(sharepoint_renewal(app.handle().clone()));
    tray::create(app.handle())?;
    create_main_window(app.handle(), true)?;
    // An update process that started this app closes its progress window now.
    #[cfg(windows)]
    crate::update::install::started(&app.package_info().version.to_string());
    publish(app.handle());
    tauri::async_runtime::spawn(startup(app.handle().clone()));
    Ok(())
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

/// The main window: on the system's glass where there is one (macOS: Liquid Glass on 26 and later,
/// vibrancy before; Windows 11: Mica), the page leaving its own background transparent. The page
/// learns the material and the title bar from `window.__TTA_WINDOW__` (src/main.tsx).
///
/// Also made anew after its WebView2 failed (webview.rs): hidden then, until it is in the old
/// window's place.
pub(super) fn create_main_window(app: &AppHandle, visible: bool) -> tauri::Result<tauri::WebviewWindow> {
    let (width, height) = window_size(app);
    let material = window_material();
    let overlay = cfg!(target_os = "macos");
    let facts = serde_json::json!({ "material": material, "titleBar": if overlay { "overlay" } else { "system" } });
    let mut builder = devtools(WebviewWindowBuilder::new(app, MAIN, WebviewUrl::App("index.html".into())))
        .title("Tachyon to API")
        .inner_size(width, height)
        .min_inner_size(MIN_WINDOW.0, MIN_WINDOW.1)
        .center()
        .visible(visible)
        .initialization_script(format!("window.__TTA_WINDOW__ = {facts};"));
    if material.is_some() {
        // Each platform takes the first effect it knows: macOS Liquid Glass, else (macOS 15 and
        // earlier) the vibrancy material; Windows Mica.
        let effects = vec![Effect::LiquidGlassRegular, Effect::UnderWindowBackground, Effect::Mica];
        let radius = Some(WINDOW_RADIUS); // macOS only
        builder = builder.transparent(true).effects(WindowEffectsConfig { effects, radius, ..Default::default() });
    }
    #[cfg(target_os = "macos")]
    {
        // No title bar: the traffic lights sit on the navigation's glass panel (App.tsx), the close
        // button centered on the corner's center. x is its left edge (it is 14 wide); its center
        // comes out at y - 2 (measured on macOS 27; tao only changes the title bar's height).
        let lights = tauri::LogicalPosition::new(WINDOW_RADIUS - 7.0, WINDOW_RADIUS + 2.0);
        builder = builder.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true).traffic_light_position(lights);
    }
    let window = builder.build()?;
    #[cfg(target_os = "macos")]
    {
        super::set_dock_icon();
        round_corners(&window)?;
    }
    super::watch_webview(&window);
    Ok(window)
}

/// The window's shape on macOS is the glass's rounded rectangle, and two things have to follow it:
/// - the page, which paints up to its view's square corners (the tint, the top bar's scroll edge,
///   a dialog's dimming) and would show outside the glass. CSS cannot clip it: the page scrolls,
///   and a clip scrolls with it;
/// - the window itself (see round_window).
#[cfg(target_os = "macos")]
fn round_corners(window: &tauri::WebviewWindow) -> tauri::Result<()> {
    use objc2::{msg_send, runtime::AnyObject};
    // SAFETY: with_webview runs this on the main thread, with the window's own WKWebView and
    // NSWindow; the messages are CALayer's and NSView's documented ones.
    window.with_webview(|webview| unsafe {
        let view = webview.inner().cast::<AnyObject>();
        let _: () = msg_send![view, setWantsLayer: true];
        let layer: *mut AnyObject = msg_send![view, layer];
        let _: () = msg_send![layer, setCornerRadius: WINDOW_RADIUS];
        let _: () = msg_send![layer, setMasksToBounds: true];
        round_window(webview.ns_window().cast());
    })
}

/// The system draws the outline and the shadow of the window that has the focus along the
/// window's own corners (16), not along the glass: a black line standing off each corner. AppKit
/// has no public way to round a window more, so the window's class gets the private
/// `-_cornerRadius`, answering for this window only, and the window is told its corners changed.
/// Without either method (another macOS) the corners stay the system's.
///
/// # Safety
///
/// `window` is the main window's NSWindow, on the main thread.
#[cfg(target_os = "macos")]
unsafe fn round_window(window: *mut objc2::runtime::AnyObject) {
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{msg_send, sel};
    use std::sync::atomic::{AtomicPtr, Ordering};
    use std::sync::OnceLock;

    static ROUNDED: AtomicPtr<AnyObject> = AtomicPtr::new(std::ptr::null_mut());
    static ABOVE: OnceLock<&'static AnyClass> = OnceLock::new();

    extern "C-unwind" fn corner_radius(this: &AnyObject, _: Sel) -> f64 {
        if std::ptr::eq(this, ROUNDED.load(Ordering::Relaxed)) {
            return WINDOW_RADIUS;
        }
        // The other windows of this class (login, update progress): what the system says.
        match ABOVE.get() {
            // SAFETY: `above` is this window's superclass, which answers -_cornerRadius (checked below).
            Some(above) => unsafe { msg_send![super(this, *above), _cornerRadius] },
            None => 16.0,
        }
    }

    // `-class`, not the object's class: key-value observing has put a class of its own on top.
    // SAFETY: the caller's promise: `window` is a live NSWindow.
    let class: &'static AnyClass = unsafe { msg_send![&*window, class] };
    let Some(above) = class.superclass() else { return };
    if !above.responds_to(sel!(_cornerRadius)) || !above.responds_to(sel!(_cornerMaskChanged)) {
        log::warn!("this macOS cannot round the window's corners; the focused window's outline stays square");
        return;
    }
    ABOVE.get_or_init(|| above);
    ROUNDED.store(window, Ordering::Relaxed);
    // SAFETY: `corner_radius` has the C signature of a method returning a double ("d@:"), which
    // is what an Imp is called with; the class and the window are live (the caller's promise).
    unsafe {
        // Refused when the class has the method already (a second main window), which is fine.
        let imp: Imp = std::mem::transmute(corner_radius as extern "C-unwind" fn(&AnyObject, Sel) -> f64);
        objc2::ffi::class_addMethod(std::ptr::from_ref(class).cast_mut(), sel!(_cornerRadius), imp, c"d@:".as_ptr());
        let _: () = msg_send![&*window, _cornerMaskChanged];
    }
}

/// The system material under the main window: "glass" (macOS), "mica" (Windows 11), or none
/// (Windows 10, Linux), where the page paints its own background.
pub(crate) fn window_material() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        Some("glass")
    } else {
        mica_supported().then_some("mica")
    }
}

#[cfg(windows)]
fn mica_supported() -> bool {
    windows_version::OsVersion::current().build >= 22000
}

#[cfg(not(windows))]
fn mica_supported() -> bool {
    false
}

/// WANTED_WINDOW, shrunk to fit the primary monitor's work area (taskbar excluded) on small or
/// highly scaled screens.
fn window_size(app: &AppHandle) -> (f64, f64) {
    let Ok(Some(monitor)) = app.primary_monitor() else { return WANTED_WINDOW };
    let area = monitor.work_area().size.to_logical::<f64>(monitor.scale_factor());
    // Leave room for the title bar and a margin.
    let fit = |wanted: f64, room: f64, min: f64| wanted.min(room * 0.92 - 40.0).max(min);
    (fit(WANTED_WINDOW.0, area.width, MIN_WINDOW.0), fit(WANTED_WINDOW.1, area.height, MIN_WINDOW.1))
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
    tauri::async_runtime::spawn(knowledge_loop(app.clone()));
    tauri::async_runtime::spawn(retry_loop(app.clone()));
    tauri::async_runtime::spawn(read_teams_at_start(app.clone()));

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
        let dumps = server::prune_dumps(&state.paths.dumps, server::DUMP_MAX_AGE);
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
