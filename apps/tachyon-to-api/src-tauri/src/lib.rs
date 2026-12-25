mod app;
mod attachments;
mod catalog;
mod clients;
mod commands;
mod config;
mod i18n;
mod login;
mod measure;
mod prompt;
mod routing;
mod server;
mod status;
mod tachyon;
#[cfg(test)]
mod testing;
mod toolcall;
mod trace;
mod tray;
mod watchdog;

use app_desktop::update;
use app_shared::{atomic, json, net, problem, requests};
use tauri_plugin_log::{RotationStrategy, Target, TargetKind, TimezoneStrategy};

#[cfg(windows)]
pub use clients::{launch_main, LAUNCH_ARG};
#[cfg(windows)]
pub use app_desktop::update::install::{main as update_main, ARG as UPDATE_ARG};
pub use watchdog::{launch_main as watchdog_launch, main as watchdog_main, ARG as WATCHDOG_ARG, LAUNCH_ARG as WATCHDOG_LAUNCH_ARG};

const LOG_NAME: &str = "tachyon-to-api";

/// First of all, in every process of the app.
pub fn describe() {
    app_desktop::describe(app_desktop::About {
        title: "Tachyon to API",
        identifier: "io.github.fyellow123.tachyon-to-api",
        program: "tachyon-to-api",
        manifest: "latest",
        suffix: "",
        icon: include_bytes!("../icons/icon.png"),
        running: app::is_running,
        context,
    });
}

fn log_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    // The usual log takes info and above. Below that is the trace log's (trace.rs): the logger
    // lets everything through, and while the trace log is off log's own max level stays at
    // info (app::setup, trace::stop), so that the lines below it are not even made.
    let usual = |metadata: &log::Metadata| metadata.level() <= log::Level::Info;
    let trace = tauri_plugin_log::fern::Dispatch::new().chain(tauri_plugin_log::fern::Output::call(trace::write));
    tauri_plugin_log::Builder::new()
        .level(log::LevelFilter::Trace)
        .targets([
            Target::new(TargetKind::Stdout).filter(usual),
            Target::new(TargetKind::LogDir { file_name: Some(LOG_NAME.into()) }).filter(usual),
            Target::new(TargetKind::Dispatch(trace)).filter(trace::takes),
        ])
        .max_file_size(2_000_000)
        .rotation_strategy(RotationStrategy::KeepSome(2))
        .timezone_strategy(TimezoneStrategy::UseLocal)
        .build()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // An update is being installed: the installer has to replace this exe. The update process
    // shows its progress instead, and starts the app when it is done (update/install.rs).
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
            commands::set_routing,
            commands::set_master,
            commands::route_now,
            commands::set_default_model,
            commands::set_default_effort,
            commands::relogin,
            commands::logout,
            commands::request_days,
            commands::request_log,
            commands::request_dump,
            commands::usage,
            commands::capacities,
            commands::measure_capacity,
            commands::get_settings,
            commands::save_settings,
            commands::check_address,
            commands::open_folder,
            commands::set_trace,
            commands::check_update,
            commands::install_update,
            commands::install_client,
            commands::uninstall_client,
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
