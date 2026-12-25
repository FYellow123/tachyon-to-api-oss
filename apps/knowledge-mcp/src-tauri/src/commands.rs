//! Commands the window calls (`api` in ui/src/api.ts), named as Tachyon to API's.

use app_shared::config::Common;
use app_shared::knowledge::protocol::{Choice, Command};
use app_shared::knowledge::{Linked, McpClient};
use app_shared::port::{self, AddressCheck};
use app_shared::problem::Problem;
use app_shared::requests::{find_dumps, Record};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

use crate::app::App;
use crate::status::Status;

fn current(app: &AppHandle) -> Status {
    app.state::<App>().snapshot()
}

/// Have the knowledge library do something; the status after it.
async fn knowledge(app: AppHandle, command: Command) -> Result<Status, Problem> {
    app.state::<App>().knowledge::<Value>(command).await?;
    Ok(current(&app))
}

#[tauri::command]
pub fn status(app: AppHandle) -> Status {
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
pub fn get_settings(app: AppHandle) -> Common {
    Common::clone(&app.state::<App>().cfg())
}

#[tauri::command]
pub async fn save_settings(app: AppHandle, settings: Common) -> Result<Status, Problem> {
    crate::app::save_settings(&app, settings).await?;
    Ok(current(&app))
}

/// The settings page, before a new address is saved: what listening there would meet.
#[tauri::command]
pub async fn check_address(app: AppHandle, host: String, port: u16) -> AddressCheck {
    let url = app.state::<App>().status().url.clone();
    let ours = url.and_then(|url| url::Url::parse(&url).ok()).and_then(|url| url.port());
    port::check_address(&host, port, ours).await
}

#[tauri::command]
pub fn open_folder(app: AppHandle, folder: String) -> Result<(), Problem> {
    let state = app.state::<App>();
    let path = match folder.as_str() {
        "logs" => &state.paths.logs,
        "data" => &state.paths.data,
        _ => return Err(Problem::new("folder.unknown").arg("folder", &folder)),
    };
    let problem = || Problem::new("folder.open").arg("path", path.display());
    std::fs::create_dir_all(path).map_err(|e| problem().because(e))?;
    app.opener().open_path(path.to_string_lossy(), None::<&str>).map_err(|e| problem().because(e))
}

/// Look for an update now; returns at once, the progress arrives as status events.
#[tauri::command]
pub fn check_update(app: AppHandle) {
    tauri::async_runtime::spawn(async move { crate::app::check_update(&app).await });
}

#[tauri::command]
pub fn install_update(app: AppHandle) -> Result<(), Problem> {
    crate::app::install_update(&app)
}

/// Returns when the login window is done; the progress arrives as status events.
#[tauri::command]
pub async fn knowledge_connect(app: AppHandle, services: Vec<Linked>) -> Result<Status, Problem> {
    knowledge(app, Command::Connect { services }).await
}

#[tauri::command]
pub async fn set_knowledge_mcp(app: AppHandle, enabled: bool) -> Result<Status, Problem> {
    let status = knowledge(app.clone(), Command::SetMcp { enabled }).await?;
    // Flipping the switch, either way, also asks the systems again: the way to refresh by hand.
    tauri::async_runtime::spawn(async move { app.state::<App>().ask_knowledge(Command::Check).await });
    Ok(status)
}

#[tauri::command]
pub async fn set_knowledge_mcp_client(app: AppHandle, client: McpClient, enabled: bool) -> Result<Status, Problem> {
    knowledge(app, Command::SetMcpClient { client, enabled }).await
}

#[tauri::command]
pub async fn set_knowledge_smb(app: AppHandle, enabled: bool) -> Result<Status, Problem> {
    knowledge(app, Command::SetSmb { enabled }).await
}

#[tauri::command]
pub async fn set_knowledge_teams(app: AppHandle, enabled: bool) -> Result<Status, Problem> {
    knowledge(app, Command::SetTeams { enabled }).await
}

#[tauri::command]
pub async fn knowledge_teams_chats(app: AppHandle, fresh: bool) -> Result<Value, Problem> {
    app.state::<App>().knowledge(Command::TeamsChats { fresh }).await
}

#[tauri::command]
pub async fn choose_knowledge_teams(app: AppHandle, choices: Vec<Choice>, excluded: bool) -> Result<Status, Problem> {
    knowledge(app, Command::ChooseTeams { choices, excluded }).await
}

#[tauri::command]
pub async fn open_teams_permission(app: AppHandle) -> Result<(), Problem> {
    crate::app::open_teams_permission(&app).await
}

#[tauri::command]
pub fn quit(app: AppHandle) {
    crate::app::request_exit(&app);
}
