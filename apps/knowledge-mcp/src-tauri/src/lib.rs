//! Knowledge MCP: the company knowledge search for Claude Code, Codex, OpenCode and Kiro, as
//! an app of its own. The search is in the knowledge library (a DLL, crates/knowledge) that Tachyon to API
//! loads too; this app is the window, the tray icon and the port around it. It shares the settings
//! and the address with Tachyon to API, and only one of the two runs (app_shared::running).

mod app;
mod commands;
mod server;
mod status;
mod text;
mod tray;

use app_desktop::update;
use tauri_plugin_log::{RotationStrategy, Target, TargetKind, TimezoneStrategy};

#[cfg(windows)]
pub use app_desktop::update::install::{main as update_main, ARG as UPDATE_ARG};

const LOG_NAME: &str = "knowledge-mcp";

/// First of all, in every process of the app.
pub fn describe() {
    app_desktop::describe(app_desktop::About {
        title: "Knowledge MCP",
        identifier: "io.github.fyellow123.knowledge-mcp",
        program: "knowledge-mcp",
        manifest: "latest-knowledge-mcp",
        suffix: "-knowledge-mcp",
        icon: include_bytes!("../icons/icon.png"),
        running: app::is_running,
        context,
    });
}

fn log_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    // Beside Tachyon to API's.
    let file = match app_shared::config::log_folder() {
        Some(path) => TargetKind::Folder { path, file_name: Some(LOG_NAME.into()) },
        None => TargetKind::LogDir { file_name: Some(LOG_NAME.into()) },
    };
    tauri_plugin_log::Builder::new()
        .level(log::LevelFilter::Info)
        .targets([Target::new(TargetKind::Stdout), Target::new(file)])
        .max_file_size(2_000_000)
        .rotation_strategy(RotationStrategy::KeepSome(2))
        .timezone_strategy(TimezoneStrategy::UseLocal)
        .build()
}

pub fn run() {
    // An update is being installed: the installer has to replace this exe. The update process
    // shows its progress instead, and starts the app when it is done.
    #[cfg(windows)]
    if update::install::in_progress() {
        update::install::request_show();
        return;
    }
    let app = tauri::Builder::default()
        // First: a second start only shows this app's window, then exits.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| app::second_start(app)))
        .plugin(log_plugin())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            commands::status,
            commands::request_days,
            commands::request_log,
            commands::request_dump,
            commands::get_settings,
            commands::save_settings,
            commands::check_address,
            commands::open_folder,
            commands::check_update,
            commands::install_update,
            commands::knowledge_connect,
            commands::set_knowledge_mcp,
            commands::set_knowledge_mcp_client,
            commands::set_knowledge_smb,
            commands::set_knowledge_teams,
            commands::knowledge_teams_chats,
            commands::choose_knowledge_teams,
            commands::open_teams_permission,
            commands::quit,
        ])
        .setup(app::setup)
        .build(context())
        .expect("error while building the app");
    app.run(app::on_run_event);
}

fn context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_identifier_is_the_configured_one() {
        super::describe();
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], app_desktop::about().identifier);
        assert_eq!(conf["productName"], app_desktop::about().title);
    }
}
