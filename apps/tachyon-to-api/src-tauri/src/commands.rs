//! Commands the window calls (`api` in src/api.ts).

mod models;
mod usage;

use serde::Serialize;
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

use app_shared::knowledge::protocol::{Choice, Command};
use app_shared::knowledge::Linked;
use serde_json::Value;
use crate::config::Config;
use crate::requests::{find_dumps, Record};
use crate::routing::{Client, McpClient};
use crate::problem::Problem;
use crate::status::Status;
use crate::app::App;

// Globs: they also carry the hidden macros #[tauri::command] adds, which generate_handler! needs
// beside each command.
pub use models::*;
pub use usage::*;

fn current(app: &AppHandle) -> Status {
    app.state::<App>().snapshot()
}

/// Have the knowledge library do something (crates/knowledge); the status after it.
async fn knowledge(app: AppHandle, command: Command) -> Result<Status, Problem> {
    app.state::<App>().knowledge::<Value>(command).await?;
    Ok(current(&app))
}

#[tauri::command]
pub fn status(app: AppHandle) -> Status {
    current(&app)
}

#[tauri::command]
pub async fn set_routing(app: AppHandle, client: Client, enabled: bool) -> Result<Status, Problem> {
    crate::app::set_routing(&app, client, enabled).await?;
    Ok(current(&app))
}

/// Route Claude Code now, though sessions of it run that go over to the proxy with it.
#[tauri::command]
pub async fn route_now(app: AppHandle) -> Result<Status, Problem> {
    crate::app::route_now(&app).await?;
    Ok(current(&app))
}

/// The settings page, before a new proxy address is saved: what listening there would meet.
#[tauri::command]
pub async fn check_address(app: AppHandle, host: String, port: u16) -> crate::server::AddressCheck {
    let url = app.state::<App>().status().url.clone();
    let ours = url.and_then(|url| url::Url::parse(&url).ok()).and_then(|url| url.port());
    crate::server::check_address(&host, port, ours).await
}

/// The master switch: off pauses all routing (the client switches are kept).
#[tauri::command]
pub async fn set_master(app: AppHandle, enabled: bool) -> Result<Status, Problem> {
    crate::app::set_master(&app, enabled).await?;
    Ok(current(&app))
}

#[tauri::command]
pub async fn set_default_model(app: AppHandle, model: String) -> Result<Status, Problem> {
    crate::app::set_default_model(&app, model).await?;
    Ok(current(&app))
}

#[tauri::command]
pub async fn set_default_effort(app: AppHandle, effort: String) -> Result<Status, Problem> {
    crate::app::set_default_effort(&app, effort).await?;
    Ok(current(&app))
}

/// Returns at once; the login's progress arrives as status events.
#[tauri::command]
pub fn relogin(app: AppHandle) {
    tauri::async_runtime::spawn(async move { crate::app::relogin(&app).await });
}

/// Returns once logged out.
#[tauri::command]
pub async fn logout(app: AppHandle) -> Status {
    crate::app::logout(&app).await;
    current(&app)
}

#[tauri::command]
pub async fn request_days(app: AppHandle) -> Vec<String> {
    app.state::<App>().requests.days()
}

#[tauri::command]
pub async fn request_log(app: AppHandle, day: String) -> Vec<Record> {
    app.state::<App>().requests.day(&day)
}

#[derive(Serialize)]
pub struct Dump {
    prompt: Option<String>,
    output: Option<String>,
}

#[tauri::command]
pub async fn request_dump(app: AppHandle, id: String) -> Dump {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Dump { prompt: None, output: None };
    }
    let (prompt, output) = find_dumps(&app.state::<App>().paths.dumps, &id);
    Dump { prompt, output }
}

#[tauri::command]
pub fn get_settings(app: AppHandle) -> Config {
    Config::clone(&app.state::<App>().cfg())
}

#[tauri::command]
pub async fn save_settings(app: AppHandle, settings: Config) -> Result<Status, Problem> {
    crate::app::save_settings(&app, settings).await?;
    Ok(current(&app))
}

#[tauri::command]
pub fn open_folder(app: AppHandle, folder: String) -> Result<(), Problem> {
    let state = app.state::<App>();
    let path = match folder.as_str() {
        "logs" => &state.paths.log_dir,
        "data" => &state.paths.data_dir,
        // The day's folder of the trace log while it is on, else the folder of all days.
        "trace" => &crate::trace::day_folder().unwrap_or_else(|| state.paths.log_dir.join(crate::trace::FOLDER)),
        _ => return Err(Problem::new("folder.unknown").arg("folder", &folder)),
    };
    let problem = || Problem::new("folder.open").arg("path", path.display());
    std::fs::create_dir_all(path).map_err(|e| problem().because(e))?;
    app.opener().open_path(path.to_string_lossy(), None::<&str>).map_err(|e| problem().because(e))
}

/// The trace log's switch (Settings, advanced): on for this run of the app only.
#[tauri::command]
pub async fn set_trace(app: AppHandle, enabled: bool) -> Result<Status, Problem> {
    crate::app::set_trace(&app, enabled).await?;
    Ok(current(&app))
}

/// Install a client, as one of the kinds the app can install of it (Found::installs; None: the
/// usual one); returns once installed. The
/// download's progress arrives as "client_progress" events, the rest as status events.
#[tauri::command]
pub async fn install_client(app: AppHandle, client: Client, kind: Option<crate::clients::Kind>) -> Result<Status, Problem> {
    crate::app::install_client(&app, client, kind).await?;
    Ok(current(&app))
}

/// Uninstall what the app installs (native installs, desktop apps);
/// `delete_data`: the client's config and history too.
#[tauri::command]
pub async fn uninstall_client(app: AppHandle, client: Client, delete_data: bool) -> Result<Status, Problem> {
    crate::app::uninstall_client(&app, client, delete_data).await?;
    Ok(current(&app))
}

/// Look for an update now; returns at once, the progress arrives as status events.
#[tauri::command]
pub fn check_update(app: AppHandle) {
    tauri::async_runtime::spawn(async move { crate::app::check_update(&app).await });
}

/// "Restart to install": quit, install the downloaded update behind the progress window, and
/// start the app again.
#[tauri::command]
pub fn install_update(app: AppHandle) -> Result<(), Problem> {
    crate::app::install_update(&app)
}

/// Connect Confluence / Jira / Bitbucket / Backlog / SharePoint: one login window takes them in
/// turn, and the app creates a token for each (SharePoint: keeps the login session). Returns when
/// the window is done; the progress arrives as status events.
#[tauri::command]
pub async fn knowledge_connect(app: AppHandle, services: Vec<Linked>) -> Result<Status, Problem> {
    knowledge(app, Command::Connect { services }).await
}

/// The MCP switch: offer the company search to Claude Code, OpenCode and Kiro, or stop.
#[tauri::command]
pub async fn set_knowledge_mcp(app: AppHandle, enabled: bool) -> Result<Status, Problem> {
    let status = knowledge(app.clone(), Command::SetMcp { enabled }).await?;
    // Flipping the switch, either way, also asks the systems again: the way to refresh what the
    // tile says by hand (2026-11-12; switching on asks the file server too, see set_mcp). Not
    // waited for: the switch answers at once.
    tauri::async_runtime::spawn(async move { app.state::<App>().ask_knowledge(Command::Check).await });
    Ok(status)
}

/// The switch of Claude Code, OpenCode or Kiro under the MCP switch (a click on its box in the MCP
/// page's diagram): register the search in it while the MCP switch is on, or not.
#[tauri::command]
pub async fn set_knowledge_mcp_client(app: AppHandle, client: McpClient, enabled: bool) -> Result<Status, Problem> {
    knowledge(app, Command::SetMcpClient { client, enabled }).await
}

/// The file server's switch (a click on its box in the diagram): search it with the others, or not.
#[tauri::command]
pub async fn set_knowledge_smb(app: AppHandle, enabled: bool) -> Result<Status, Problem> {
    knowledge(app, Command::SetSmb { enabled }).await
}

/// The switch of the Teams messages (a click on their box in the diagram): search them with the
/// others, or not.
#[tauri::command]
pub async fn set_knowledge_teams(app: AppHandle, enabled: bool) -> Result<Status, Problem> {
    knowledge(app, Command::SetTeams { enabled }).await
}

/// The chats, channels and meetings the Teams app keeps messages of, the ones used last first: as
/// last read (at once, when they were), or `fresh`.
#[tauri::command]
pub async fn knowledge_teams_chats(app: AppHandle, fresh: bool) -> Result<Value, Problem> {
    app.state::<App>().knowledge(Command::TeamsChats { fresh }).await
}

/// Leave Teams chats, teams or whole kinds of chats out of the search, or take them back in.
#[tauri::command]
pub async fn choose_knowledge_teams(app: AppHandle, choices: Vec<Choice>, excluded: bool) -> Result<Status, Problem> {
    knowledge(app, Command::ChooseTeams { choices, excluded }).await
}

/// The page of the system settings where the user lets the app read the Teams app's data (macOS).
#[tauri::command]
pub async fn open_teams_permission(app: AppHandle) -> Result<(), Problem> {
    crate::app::open_teams_permission(&app).await
}

/// Same as the tray's quit.
#[tauri::command]
pub fn quit(app: AppHandle) {
    crate::app::request_exit(&app);
}
