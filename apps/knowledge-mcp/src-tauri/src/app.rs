//! The running app: its state, starting and quitting, and what the knowledge library asks of it
//! (`Hosting`).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

use app_desktop::login::LoginWindows;
use app_desktop::window::{create_main_window, hide_main, rebuilding_main, show_main, MAIN};
use app_shared::clients::{self, Client, Places};
use app_shared::config::{self, Common};
use app_shared::knowledge::protocol::{Ask, Command, Event, Folders, Host, Saved, Settings, Setup, Tell};
use app_shared::knowledge::remote::{library_path, Remote};
use app_shared::knowledge::{push_notice, KnowledgeStatus, Level, Linked, McpClient, Notice};
use app_shared::problem::Problem;
use app_shared::requests::RequestLog;
use app_shared::{lang, no_proxy, port, running};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use tokio_util::sync::CancellationToken;

use crate::server::{router, Shared};
use crate::status::{Clients, Found, Status};
use crate::text::t;
use crate::update::{self, Outcome, UpdateState};
use crate::{tray, LOG_NAME};

/// The page of the macOS system settings where the user lets the app read the Teams app's data.
const TEAMS_PERMISSION_PAGE: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders";
/// How often the clients are looked for: one that was installed gets the MCP server.
const LOOK_EVERY: Duration = Duration::from_secs(60);
/// How often a Tachyon to API is looked for that does not have this app quit (up to 1.4.1).
const LOOK_FOR_TACHYON_EVERY: Duration = Duration::from_secs(3);
const PRUNE_EVERY: Duration = Duration::from_secs(24 * 3600);
/// For the tool calls in progress when the app quits.
const CALLS_END_WITHIN: Duration = Duration::from_secs(3);

/// For the system to take a notification of an app that ends right after it.
const NOTIFICATION_SENT: Duration = Duration::from_millis(1500);

// The app's quitting state.
const RUNNING: u8 = 0;
const QUITTING: u8 = 1;
const DONE: u8 = 2;

/// Where the app keeps its files: beside Tachyon to API's, which has the same settings, index of
/// the file server and log of the tools' calls (app_shared::config). The logs are there too, in a file of its own.
pub struct Paths {
    config: PathBuf,
    /// Which of the two apps runs (app_shared::running).
    running: PathBuf,
    /// What no_proxy.rs has to take back.
    no_proxy: PathBuf,
    pub dumps: PathBuf,
    pub data: PathBuf,
    pub logs: PathBuf,
}

/// Where the app listens.
struct Listening {
    host: String,
    port: u16,
    url: String,
    stop: CancellationToken,
    /// Cancelled once it has stopped and its calls have ended.
    done: CancellationToken,
}

pub struct App {
    /// The company search (a DLL); Err: why it could not be loaded.
    library: Result<Arc<Remote>, Problem>,
    cfg: RwLock<Arc<Common>>,
    status: Mutex<Status>,
    /// Of the newest status the library sent.
    knowledge_seq: AtomicU64,
    /// Serializes changes of the settings.
    settings: tokio::sync::Mutex<()>,
    listening: tokio::sync::Mutex<Option<Listening>>,
    /// Held while the clients' config files are written.
    client_files: tokio::sync::Mutex<()>,
    pub requests: RequestLog,
    pub paths: Paths,
    tray: Mutex<Option<tray::View>>,
    exit: AtomicU8,
    /// A downloaded update, installed when the app quits.
    update: Mutex<Option<update::Pending>>,
    restart_after_update: AtomicBool,
    /// Serializes update checks.
    update_check: tokio::sync::Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl App {
    pub fn status(&self) -> MutexGuard<'_, Status> {
        lock(&self.status)
    }

    /// The status as it is now, newer (`seq`) than every one sent before.
    pub fn snapshot(&self) -> Status {
        let mut status = self.status();
        status.health = status.compute_health();
        status.seq += 1;
        status.clone()
    }

    pub fn cfg(&self) -> Arc<Common> {
        self.cfg.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Save new settings and put them in force; the caller holds `settings`.
    fn change_cfg(&self, cfg: Common) -> Result<(), Problem> {
        cfg.save(&self.paths.config).map_err(|e| Problem::new("settings.save").because(e))?;
        self.tell(&Tell::Settings { settings: Box::new(library_settings(&cfg)) });
        self.status().knowledge.follow(&cfg.knowledge);
        *self.cfg.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(cfg);
        Ok(())
    }

    /// Have the library do something; its answer.
    pub async fn knowledge<T: DeserializeOwned>(&self, command: Command) -> Result<T, Problem> {
        match &self.library {
            Ok(library) => library.command(&command).await,
            Err(e) => Err(e.clone()),
        }
    }

    /// The same for what has no answer and may fail quietly (logged).
    pub async fn ask_knowledge(&self, command: Command) {
        if let Ok(library) = &self.library
            && let Err(e) = library.command::<Value>(&command).await
        {
            log::warn!("the knowledge library: {e}");
        }
    }

    fn tell(&self, tell: &Tell) {
        if let Ok(library) = &self.library {
            library.tell(tell);
        }
    }

    fn running(&self) -> bool {
        self.exit.load(Ordering::SeqCst) == RUNNING
    }
}

pub fn is_running(app: &AppHandle) -> bool {
    app.try_state::<App>().is_none_or(|state| state.running())
}

fn library_settings(cfg: &Common) -> Settings {
    Settings { knowledge: cfg.knowledge.clone(), login_seconds: cfg.login.timeout_seconds, dumps: cfg.debug.enabled }
}

/// The clients that are installed, and Kiro.
fn look_for_clients() -> (Clients, Vec<McpClient>) {
    let Some(places) = Places::for_user() else { return Default::default() };
    let found = |client| Found { installations: clients::detect(client, &places) };
    let clients = Clients { claude_code: found(Client::ClaudeCode), codex: found(Client::Codex), opencode: found(Client::Opencode) };
    let kiro = clients::kiro_installed(&places);
    let there = |client: McpClient| client.client().map_or(kiro, |client| !clients.get(client).installations.is_empty());
    let installed = McpClient::ALL.into_iter().filter(|&client| there(client)).collect();
    (clients, installed)
}

// ---------------------------------------------------------------------------------------------
// Starting.

/// The app's state and main window (tauri's setup); the rest runs in the background (`startup`).
pub fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let shared = app.path().data_dir()?.join(config::FOLDER);
    let paths = Paths {
        config: app.path().config_dir()?.join(config::FOLDER).join(config::FILE),
        running: shared.join(running::FILE),
        no_proxy: shared.join(no_proxy::FILE),
        dumps: shared.join("dumps"),
        logs: match config::log_folder() {
            Some(folder) => folder,
            None => app.path().app_log_dir()?,
        },
        data: shared,
    };
    let cfg = Common::load(&paths.config).unwrap_or_else(|e| {
        match config::keep_unusable(&paths.config) {
            Some(kept) => log::error!("{e}; using the default settings (the file as it was: {})", kept.display()),
            None => log::error!("{e}; using the default settings"),
        }
        Common::default()
    });
    lang::set_ui_language(&cfg.ui.language);
    let only = tauri::async_runtime::block_on(only_this(&paths.running, &cfg));
    if let Err(shown) = only {
        log::info!("Tachyon to API is running and has the company search in it: this app leaves");
        if !shown {
            notify(app.handle(), "notify.title", t("notify.tachyon_runs", &[]));
            std::thread::sleep(NOTIFICATION_SENT); // it is handed to the system in the background
        }
        // Nothing of this app was made yet: no window, no tray icon, no library.
        std::process::exit(0);
    }
    app.manage(only.ok()); // until the process ends

    let (clients, installed) = look_for_clients();
    let folders = Folders {
        index: Some(paths.data.join("smb-index")),
        originals: Some(app.path().local_data_dir()?.join(config::FOLDER).join("originals")),
        dumps: Some(paths.dumps.clone()),
    };
    let version = app.package_info().version.to_string();
    let setup = Setup { name: app_desktop::about().title.into(), version: version.clone(), settings: library_settings(&cfg), folders, installed };
    let hosting = Arc::new(Hosting { app: app.handle().clone(), windows: LoginWindows::new(app.handle().clone()) });
    let library = library_path(&version).ok_or_else(|| Problem::error("where the app is installed is not known"));
    let library = library.and_then(|path| Remote::start(&path, &setup, hosting)).map(Arc::new);

    let mut status = Status::new(lang::ui_language(), version.clone());
    status.clients = clients;
    status.knowledge.follow(&cfg.knowledge);
    app.manage(App {
        library,
        cfg: RwLock::new(Arc::new(cfg)),
        status: Mutex::new(status),
        knowledge_seq: AtomicU64::new(0),
        settings: tokio::sync::Mutex::new(()),
        listening: tokio::sync::Mutex::new(None),
        client_files: tokio::sync::Mutex::new(()),
        requests: RequestLog::new(paths.data.join("requests")),
        paths,
        tray: Mutex::new(None),
        exit: AtomicU8::new(RUNNING),
        update: Mutex::new(None),
        restart_after_update: AtomicBool::new(false),
        update_check: tokio::sync::Mutex::new(()),
    });
    let handle = app.handle();
    let state = app.state::<App>();
    match &state.library {
        // The window lays its page out for what the first status says.
        Ok(_) => tauri::async_runtime::block_on(state.ask_knowledge(Command::Show)),
        Err(e) => {
            state.status().server_error = Some(e.clone());
            note_error(handle, "knowledge_library", e, e.to_string());
        }
    }
    tray::create(handle)?;
    create_main_window(handle, true)?;
    // An update process that started this app closes its progress window now.
    #[cfg(windows)]
    update::install::started(&version);
    publish(handle);
    tauri::async_runtime::spawn(startup(handle.clone()));
    Ok(())
}

/// Tachyon to API runs: it has the search in it, and is shown instead of this app. Some(false): it
/// could not be brought to the front (a version up to 1.4.1 does not say that it runs and has no
/// way to be asked; its port tells). The two never run side by side.
async fn show_tachyon(running: &std::path::Path, cfg: &Common) -> Option<bool> {
    if let Some(tachyon) = running::find(running, running::TACHYON).await {
        return Some(running::ask(&tachyon, "show", &cfg.server.api_key).await);
    }
    let port = port::find_proxy(&cfg.server.host, cfg.server.port, None, &mut Vec::new()).await?;
    let tachyon = running::Running { app: running::TACHYON.into(), url: port::url_of(&cfg.server.host, port) };
    Some(running::ask(&tachyon, "show", &cfg.server.api_key).await)
}

/// Be the only one of the two apps that runs. Err: Tachyon to API runs, and whether it was brought to
/// the front. While it starts or quits, this waits to see which.
async fn only_this(running: &std::path::Path, cfg: &Common) -> Result<running::OnlyOne, bool> {
    let asked = Instant::now();
    loop {
        if let Some(shown) = show_tachyon(running, cfg).await {
            return Err(shown);
        }
        if let Some(only) = running::only_one(&running.with_file_name(running::LOCK)) {
            return Ok(only);
        }
        if asked.elapsed() > running::QUIT_WITHIN {
            return Err(false);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Leave when a Tachyon to API is started that knows nothing of this app (up to 1.4.1): it would
/// go on beside it, on the next port. A newer one has this app quit before it listens.
async fn tachyon_loop(app: AppHandle) {
    let state = app.state::<App>();
    let mut strangers = Vec::new();
    while state.running() {
        tokio::time::sleep(LOOK_FOR_TACHYON_EVERY).await;
        let own = state.listening.lock().await.as_ref().map(|now| (now.host.clone(), now.port));
        let Some((host, own)) = own else { continue };
        let first = state.cfg().server.port;
        if let Some(port) = port::find_proxy(&host, first, Some(own), &mut strangers).await
            && state.running()
        {
            log::info!("a Tachyon to API that has the company search in it was started (port {port}): this app leaves");
            notify(&app, "notify.title", t("notify.tachyon_runs", &[]));
            return request_exit(&app);
        }
    }
}

async fn startup(app: AppHandle) {
    let state = app.state::<App>();
    let server = state.cfg().server.clone();
    if let Err(e) = listen(&app, &server.host, server.port).await {
        state.status().server_error = Some(e.clone());
        note_error(&app, "cannot_listen", &e, format!("the app cannot listen: {e}"));
        notify(&app, "notify.cannot_listen", e.text(lang::ui_language()));
    }
    state.ask_knowledge(Command::Run).await;
    tauri::async_runtime::spawn(clients_loop(app.clone()));
    tauri::async_runtime::spawn(tachyon_loop(app.clone()));
    tauri::async_runtime::spawn(update_loop(app.clone()));
    loop {
        state.requests.prune();
        app_shared::requests::prune_dumps(&state.paths.dumps, app_shared::requests::DUMP_MAX_AGE);
        tokio::time::sleep(PRUNE_EVERY).await;
    }
}

/// Listen on `host` from `port` on, in place of where the app listens now (which goes on when this
/// fails).
async fn listen(app: &AppHandle, host: &str, port: u16) -> Result<(), Problem> {
    let state = app.state::<App>();
    let mut listening = state.listening.lock().await;
    let old = listening.as_ref().map(|now| (now.host.clone(), now.port));
    if old.as_ref().is_some_and(|(old_host, old_port)| old_host == host && *old_port == port) {
        return Ok(());
    }
    // The same port on another host may collide with the old one: that stops first.
    let moved = old.filter(|(old_host, _)| old_host != host);
    if moved.is_some() {
        stop(listening.take()).await;
    }
    let bound = match port::bind(host, port).await {
        Ok(bound) => bound,
        Err(e) => {
            if let Some((host, port)) = moved
                && let Ok(bound) = port::bind(&host, port).await
            {
                *listening = Some(serve(app, &host, bound));
            }
            return Err(e);
        }
    };
    if bound.port != port {
        let args = [("wanted", port.to_string()), ("port", bound.port.to_string())];
        let args = args.each_ref().map(|(name, value)| (*name, value.as_str()));
        note(app, Level::Warn, "port_changed", &args, format!("port {port} is in use; the app listens on port {} instead", bound.port));
    }
    let new = serve(app, host, bound);
    let (url, old) = (new.url.clone(), listening.replace(new));
    drop(listening);
    note(app, Level::Info, "listening", &[("url", &url)], format!("listening on {url}"));
    stop(old).await;
    Ok(())
}

fn serve(app: &AppHandle, host: &str, bound: port::Bound) -> Listening {
    let state = app.state::<App>();
    let url = port::url_of(host, bound.port);
    let (stop, done) = (CancellationToken::new(), CancellationToken::new());
    let (key, quit) = (app.clone(), app.clone());
    let shared = Shared {
        library: state.library.as_ref().ok().cloned(),
        key: Arc::new(move || key.state::<App>().cfg().server.api_key.clone()),
        quit: Arc::new(move || request_exit(&quit)),
    };
    let (stopping, ended) = (stop.clone(), done.clone());
    tauri::async_runtime::spawn(async move {
        if let Err(e) = axum::serve(bound.listener, router(shared)).with_graceful_shutdown(stopping.cancelled_owned()).await {
            log::error!("the server stopped: {e}");
        }
        ended.cancel();
    });
    running::note(&state.paths.running, running::KNOWLEDGE, &url);
    {
        let mut status = state.status();
        status.url = Some(url.clone());
        if state.library.is_ok() {
            status.server_error = None;
        }
    }
    Listening { host: host.into(), port: bound.port, url, stop, done }
}

/// Take no more connections, and give the calls in progress a moment.
async fn stop(listening: Option<Listening>) {
    if let Some(listening) = listening {
        listening.stop.cancel();
        let _ = tokio::time::timeout(CALLS_END_WITHIN, listening.done.cancelled()).await;
    }
}

async fn clients_loop(app: AppHandle) {
    while app.state::<App>().running() {
        tokio::time::sleep(LOOK_EVERY).await;
        detect_clients(&app).await;
    }
}

/// Look for the clients again: one that was installed gets the MCP server.
async fn detect_clients(app: &AppHandle) {
    let state = app.state::<App>();
    let Ok((clients, installed)) = tauri::async_runtime::spawn_blocking(look_for_clients).await else { return };
    let kiro = installed.contains(&McpClient::Kiro);
    let changed = {
        let mut status = state.status();
        let changed = status.clients != clients || status.knowledge.kiro != kiro;
        status.clients = clients;
        status.knowledge.kiro = kiro;
        changed
    };
    if changed && state.running() {
        state.tell(&Tell::Installed { clients: installed });
        ensure_mcp(app, Vec::new()).await;
    }
}

/// Bring the MCP server's registrations up to date: at the app's address and with its API key, in
/// the clients that are to have it; it is taken out of `remove`.
async fn ensure_mcp(app: &AppHandle, remove: Vec<McpClient>) {
    let state = app.state::<App>();
    let url = state.listening.lock().await.as_ref().map(|listening| listening.url.clone());
    {
        let _files = state.client_files.lock().await;
        let key = Some(state.cfg().server.api_key.clone()).filter(|key| !key.is_empty());
        state.ask_knowledge(Command::Register { url: url.clone(), key, remove }).await;
        let registered = state.status().knowledge.registered.contains(&McpClient::ClaudeCode);
        if let Some(settings) = clients::claude_config_dir().map(|dir| clients::claude_settings_in(&dir)) {
            let host = url.and_then(|url| url::Url::parse(&url).ok()?.host_str().map(str::to_string));
            let changed = match host.filter(|_| registered) {
                Some(host) => no_proxy::add(&settings, &state.paths.no_proxy, &host, &app_shared::net::environment("NO_PROXY")),
                None => no_proxy::remove(&settings, &state.paths.no_proxy),
            };
            match changed {
                Ok(true) => log::info!("claude's NO_PROXY {} this computer ({})", if registered { "names" } else { "no longer names" }, settings.display()),
                Ok(false) => {}
                Err(e) => log::warn!("cannot keep claude's requests to the MCP server out of a proxy: {e}"),
            }
        }
    }
    publish(app);
}

// ---------------------------------------------------------------------------------------------
// Telling the window, the tray and the user.

/// Send the status to the window, and to the tray if what it shows changed.
pub fn publish(app: &AppHandle) {
    let state = app.state::<App>();
    let status = state.snapshot();
    let _ = app.emit("status", &status);
    let view = tray::View::of(&status);
    let changed = lock(&state.tray).replace(view.clone()).as_ref() != Some(&view);
    if changed {
        let handle = app.clone();
        // Drawn on the main thread, in the order of the statuses.
        let _ = app.run_on_main_thread(move || {
            let newest = lock(&handle.state::<App>().tray).clone();
            if let Some(view) = newest {
                tray::update(&handle, &view);
            }
        });
    }
}

/// Rebuild the tray menu whatever it shows: a click on a check item toggles its mark by itself.
pub fn redraw_tray(app: &AppHandle) {
    *lock(&app.state::<App>().tray) = None;
    publish(app);
}

fn add_notice(app: &AppHandle, level: Level, key: String, args: BTreeMap<String, String>, error: Option<Problem>, text: String) {
    match level {
        Level::Info => log::info!("{text}"),
        Level::Warn => log::warn!("{text}"),
        Level::Error => log::error!("{text}"),
    }
    let time = chrono::Local::now().format("%H:%M:%S").to_string();
    push_notice(&mut app.state::<App>().status().notices, Notice { time, level, key, args, error });
    publish(app);
}

/// Log `text` and add the event to "recent events" (the window words it from key + args).
fn note(app: &AppHandle, level: Level, key: &str, args: &[(&str, &str)], text: String) {
    let args = args.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
    add_notice(app, level, key.into(), args, None, text);
}

fn note_error(app: &AppHandle, key: &str, error: &Problem, text: String) {
    add_notice(app, Level::Error, key.into(), BTreeMap::new(), Some(error.clone()), text);
}

fn notify(app: &AppHandle, title: &str, body: String) {
    if let Err(e) = app.notification().builder().title(t(title, &[])).body(body).show() {
        log::warn!("cannot show a notification: {e}");
    }
}

/// The system settings, where the user allows the app to read the Teams app's data.
pub async fn open_teams_permission(app: &AppHandle) -> Result<(), Problem> {
    app.opener().open_url(TEAMS_PERMISSION_PAGE, None::<&str>).map_err(|e| Problem::new("teams.no_settings").because(e))?;
    app.state::<App>().knowledge::<Value>(Command::AwaitTeams).await.map(|_| ())
}

/// The app as the library sees it.
struct Hosting {
    app: AppHandle,
    windows: LoginWindows,
}

impl Host for Hosting {
    fn event(&self, event: Event) {
        match event {
            Event::Log { level, target, text } => {
                let level = level.parse().unwrap_or(log::Level::Info);
                log::log!(target: &target, level, "{text}");
            }
            Event::CloseWindow { window } => self.windows.close(window),
            // The library is started before the app's state is there.
            _ if self.app.try_state::<App>().is_none() => {}
            Event::Status { seq, status } => self.show(seq, *status),
            Event::Note { level, key, args, error, text } => add_notice(&self.app, level, key, args, error, text),
            Event::Invalid { service } => {
                let key = if service == Linked::SharePoint { "notify.login_invalid" } else { "notify.invalid" };
                notify(&self.app, "notify.title", t(key, &[("service", service.label())]));
            }
            Event::Record { record } => {
                self.app.state::<App>().requests.observe(&record);
                let _ = self.app.emit("request", record);
            }
            Event::Call { call } => {
                let _ = self.app.emit("knowledge_call", call);
            }
        }
    }

    fn ask(&self, ask: Ask) -> Result<Value, Problem> {
        let answer = match ask {
            Ask::Save { base, new } => {
                let state = self.app.state::<App>();
                // The settings page may be saving: it is waited for, and `base` compared after it.
                let _settings = tauri::async_runtime::block_on(state.settings.lock());
                let now = state.cfg();
                serde_json::to_value(if now.knowledge == *base {
                    state.change_cfg(Common { knowledge: *new, ..Common::clone(&now) })?;
                    Saved::Done
                } else {
                    Saved::Stale { settings: Box::new(now.knowledge.clone()) }
                })
            }
            Ask::Register { remove } => {
                tauri::async_runtime::block_on(ensure_mcp(&self.app, remove));
                Ok(Value::Null)
            }
            Ask::OpenWindow { .. } | Ask::Go { .. } | Ask::Window { .. } => return self.windows.answer(ask),
        };
        answer.map_err(Problem::error)
    }
}

impl Hosting {
    fn show(&self, seq: u64, knowledge: KnowledgeStatus) {
        let state = self.app.state::<App>();
        {
            let mut status = state.status();
            // They come from several threads: an older one may be late.
            if seq <= state.knowledge_seq.load(Ordering::SeqCst) {
                return;
            }
            state.knowledge_seq.store(seq, Ordering::SeqCst);
            status.knowledge = knowledge;
            // A switch may have been flipped after it was sent.
            status.knowledge.follow(&state.cfg().knowledge);
        }
        publish(&self.app);
    }
}

// ---------------------------------------------------------------------------------------------
// The settings page.

/// Save and apply new settings right away; nothing changes when they cannot be applied.
pub async fn save_settings(app: &AppHandle, settings: Common) -> Result<(), Problem> {
    let state = app.state::<App>();
    let _settings = state.settings.lock().await;
    if !state.running() {
        return Err(Problem::new("app.quitting"));
    }
    let old = state.cfg();
    let mut new = settings.checked().map_err(|e| Problem::new("settings.invalid").because(e))?;
    new.knowledge.keep_switches(&old.knowledge);
    if new == *old {
        return Ok(());
    }
    let server = new.server.clone();
    if (&old.server.host, old.server.port) != (&server.host, server.port) {
        listen(app, &server.host, server.port).await?;
    }
    let (language, knowledge) = (new.ui.language.clone(), new.knowledge != old.knowledge);
    let saved = state.change_cfg(new);
    if saved.is_ok() {
        lang::set_ui_language(&language);
        state.status().language = lang::ui_language();
        note(app, Level::Info, "settings_saved", &[], "settings saved".into());
        if knowledge {
            state.ask_knowledge(Command::Edited { old: Box::new(old.knowledge.clone()) }).await;
        }
    }
    // The registrations carry the address (which is in force already, saved or not) and the API key.
    if old.server != server {
        ensure_mcp(app, Vec::new()).await;
    }
    saved
}

// ---------------------------------------------------------------------------------------------
// Updates (app_desktop::update).

async fn update_loop(app: AppHandle) {
    while app.state::<App>().running() {
        check_update(&app).await;
        tokio::time::sleep(update::CHECK_EVERY).await;
    }
}

/// "Restart to install": quit, install the downloaded update behind the progress window, and start
/// the app again.
pub fn install_update(app: &AppHandle) -> Result<(), Problem> {
    let state = app.state::<App>();
    if lock(&state.update).is_none() {
        return Err(Problem::new("update.none_downloaded"));
    }
    state.restart_after_update.store(true, Ordering::SeqCst);
    request_exit(app);
    Ok(())
}

/// Look for a newer version now and download it; installed when the app quits.
pub async fn check_update(app: &AppHandle) {
    let state = app.state::<App>();
    let _checking = state.update_check.lock().await;
    let sources = update::sources();
    let have = lock(&state.update).as_ref().map(|pending| pending.version().to_string());
    let set = |update: UpdateState| {
        state.status().update = update;
        publish(app);
    };
    if sources.is_empty() {
        return set(have.map_or(UpdateState::Off, |version| UpdateState::Ready { version }));
    }
    set(UpdateState::Checking);
    let downloading = |version: &str| set(UpdateState::Downloading { version: version.into() });
    match update::check_and_download(app, &sources, have.as_deref(), downloading).await {
        Ok(Outcome::Latest) => set(UpdateState::Latest { checked: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string() }),
        Ok(Outcome::Unchanged) => set(UpdateState::Ready { version: have.unwrap_or_default() }),
        Ok(Outcome::Downloaded(pending)) => {
            let version = pending.version().to_string();
            *lock(&state.update) = Some(*pending);
            state.status().update = UpdateState::Ready { version: version.clone() };
            note(app, Level::Info, "update_ready", &[("version", &version)], format!("update {version} downloaded; it is installed when the app quits"));
        }
        Err(error) => {
            log::warn!("update check failed: {error}");
            // A version downloaded earlier is still installed at quit.
            set(have.map_or(UpdateState::Failed { error }, |version| UpdateState::Ready { version }));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Quitting, and the app's events.

/// The app was started while it runs (the single-instance plugin): show its window. At the very
/// end of quitting an update may be being installed: the app is started again after it.
pub fn second_start(app: &AppHandle) {
    match app.try_state::<App>() {
        Some(state) if state.exit.load(Ordering::SeqCst) == DONE => {
            state.restart_after_update.store(true, Ordering::SeqCst);
            #[cfg(windows)]
            update::install::request_show();
        }
        _ => show_main(app),
    }
}

/// Quit. The MCP server stays registered in the clients, as while the app runs: the next start, of
/// this app or of Tachyon to API, serves it at the same address.
pub fn request_exit(app: &AppHandle) {
    let state = app.state::<App>();
    if state.exit.compare_exchange(RUNNING, QUITTING, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
        state.tell(&Tell::Quit);
        tauri::async_runtime::spawn(shutdown(app.clone()));
    }
}

async fn shutdown(app: AppHandle) {
    let state = app.state::<App>();
    log::info!("quitting");
    state.status().quitting = Some(0);
    publish(&app);
    hide_main(&app);
    stop(state.listening.lock().await.take()).await;
    state.tell(&Tell::ClearOriginals); // copies of company files
    if let Ok(library) = &state.library {
        let library = library.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || library.stop()).await;
    }
    // Tachyon to API may be waiting for this: from here on the shared files are its own.
    running::forget(&state.paths.running, running::KNOWLEDGE);
    state.exit.store(DONE, Ordering::SeqCst);
    let pending = lock(&state.update).take();
    if let Some(pending) = pending {
        // On Windows the process ends as the installer starts: take the tray icon away first.
        let _ = app.remove_tray_by_id(tray::ID);
        update::install(&app, pending, &state.restart_after_update, &state.paths.logs.join(format!("{LOG_NAME}.log"))).await;
    }
    app.exit(0);
}

pub fn on_run_event(app: &AppHandle, event: RunEvent) {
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
        // Back from installing a client elsewhere, say; and to see whether the tokens still work.
        RunEvent::WindowEvent { label, event: WindowEvent::Focused(true), .. } if label == MAIN => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let state = app.state::<App>();
                tokio::join!(detect_clients(&app), state.ask_knowledge(Command::Recheck));
            });
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_main(app), // the Dock icon was clicked
        // Ending without quitting: Windows ends the session.
        RunEvent::Exit => {
            if let Some(state) = app.try_state::<App>().filter(|state| state.exit.load(Ordering::SeqCst) != DONE) {
                state.tell(&Tell::ClearOriginals);
                running::forget(&state.paths.running, running::KNOWLEDGE);
            }
        }
        _ => {}
    }
}
