// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    tachyon_to_api_lib::describe();
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some(tachyon_to_api_lib::WATCHDOG_ARG) => tachyon_to_api_lib::watchdog_main(&args[2..]),
        Some(tachyon_to_api_lib::WATCHDOG_LAUNCH_ARG) => tachyon_to_api_lib::watchdog_launch(&args[2..]),
        #[cfg(windows)]
        Some(tachyon_to_api_lib::UPDATE_ARG) => tachyon_to_api_lib::update_main(&args[2..]),
        #[cfg(windows)]
        Some(tachyon_to_api_lib::LAUNCH_ARG) => tachyon_to_api_lib::launch_main(&args[2..]),
        _ => tachyon_to_api_lib::run(),
    }
}
