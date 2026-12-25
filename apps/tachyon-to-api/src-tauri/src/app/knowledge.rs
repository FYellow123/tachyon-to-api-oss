//! The company search in the app. The search itself, its MCP server and the connections are in the
//! knowledge library (a DLL, crates/knowledge); this is what it asks the app for: the login
//! windows, the settings file, the clients' configs (while nothing else writes them), and telling
//! the window and the user.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use app_shared::knowledge::protocol::{Ask, Command, Event, Folders, Host, Saved, Settings, Setup, Tell};
use app_shared::knowledge::remote::{library_path, Remote};
use app_shared::knowledge::{KnowledgeStatus, Linked, McpClient};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;

use super::notify::push_notice;
use super::switches::keep_proxy_keys;
use super::{notify, on_request, publish, App, Paths};
use crate::clients::{self, Places};
use crate::config::Config;
use crate::i18n;
use app_desktop::login::LoginWindows;
use crate::problem::Problem;
use crate::status::Status;

/// The page of the macOS system settings where the user lets the app read the Teams app's data.
const TEAMS_PERMISSION_PAGE: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders";

/// What the library works with of the settings.
pub(crate) fn library_settings(cfg: &Config, dumps: bool) -> Settings {
    Settings { knowledge: cfg.knowledge.clone(), login_seconds: cfg.login.timeout_seconds, dumps }
}

/// Load the library and start it.
pub(super) fn start(app: &AppHandle, cfg: &Config, paths: &Paths, installed: Vec<McpClient>) -> Result<Arc<Remote>, Problem> {
    let setup = Setup {
        name: "Tachyon to API".into(),
        version: app.package_info().version.to_string(),
        settings: library_settings(cfg, cfg.debug.enabled),
        folders: Folders { index: Some(paths.smb_index.clone()), originals: Some(paths.originals.clone()), dumps: Some(paths.dumps.clone()) },
        installed,
    };
    let path = library_path(&setup.version).ok_or_else(|| Problem::error("where the app is installed is not known"))?;
    let host = Arc::new(Hosting { app: app.clone(), windows: LoginWindows::new(app.clone()) });
    Remote::start(&path, &setup, host).map(Arc::new)
}

/// The clients the search can be registered in, as they are installed (as last found).
pub(super) fn installed(status: &Status, kiro: bool) -> Vec<McpClient> {
    let there = |client: McpClient| client.client().map_or(kiro, |client| status.clients.get(client).installed());
    McpClient::ALL.into_iter().filter(|&client| there(client)).collect()
}

/// Kiro (the IDE or the CLI) is installed.
pub(super) fn kiro_installed(places: Option<&Places>) -> bool {
    places.is_some_and(clients::kiro_installed)
}

impl App {
    /// Have the library do something; its answer.
    pub(crate) async fn knowledge<T: DeserializeOwned>(&self, command: Command) -> Result<T, Problem> {
        match &self.library {
            Ok(library) => library.command(&command).await,
            Err(e) => Err(e.clone()),
        }
    }

    /// The same for what has no answer and may fail quietly (logged).
    pub(crate) async fn ask_knowledge(&self, command: Command) {
        if let Ok(library) = &self.library
            && let Err(e) = library.command::<Value>(&command).await
        {
            log::warn!("the knowledge library: {e}");
        }
    }

    pub(crate) fn tell_knowledge(&self, tell: &Tell) {
        if let Ok(library) = &self.library {
            library.tell(tell);
        }
    }
}

/// Bring the MCP server's registrations up to date: at the proxy's current address (the port may
/// have changed) and with its API key, in the clients that are to have it; it is taken out of
/// `remove`. The routing waits meanwhile: it writes the same files.
pub(super) async fn ensure_mcp(app: &AppHandle, remove: Vec<McpClient>) {
    let state = app.state::<App>();
    {
        let routing = state.routing.lock().await;
        let url = routing.url().map(str::to_string);
        let key = Some(state.cfg().server.api_key.clone()).filter(|key| !key.is_empty());
        state.ask_knowledge(Command::Register { url, key, remove }).await;
    }
    keep_proxy_keys(app).await;
    publish(app);
}

/// The system settings, where the user allows the app to read the Teams app's data.
pub(crate) async fn open_teams_permission(app: &AppHandle) -> Result<(), Problem> {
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
        // The library is started before the app's state is there: only its log can come then.
        match event {
            Event::Log { level, target, text } => {
                let level = level.parse().unwrap_or(log::Level::Info);
                log::log!(target: &target, level, "{text}");
            }
            Event::CloseWindow { window } => self.windows.close(window),
            _ if self.app.try_state::<App>().is_none() => {}
            Event::Status { seq, status } => self.show(seq, *status),
            Event::Note { level, key, args, error, text } => push_notice(&self.app, level, key, args, error, text),
            Event::Invalid { service } => {
                let key = if service == Linked::SharePoint { "notify.knowledge.login_invalid" } else { "notify.knowledge.invalid" };
                notify(&self.app, "notify.knowledge.title", i18n::t(key, None, &[("service", service.label())]));
            }
            Event::Record { record } => on_request(&self.app, &record),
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
                let saved = if now.knowledge == *base {
                    state.update_cfg(|cfg| cfg.knowledge = *new)?;
                    Saved::Done
                } else {
                    Saved::Stale { settings: Box::new(now.knowledge.clone()) }
                };
                serde_json::to_value(saved)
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
