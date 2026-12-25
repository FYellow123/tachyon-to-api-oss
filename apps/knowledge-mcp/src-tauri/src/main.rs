// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    knowledge_mcp_lib::describe();
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().collect();
        if args.get(1).is_some_and(|arg| arg == knowledge_mcp_lib::UPDATE_ARG) {
            return knowledge_mcp_lib::update_main(&args[2..]);
        }
    }
    knowledge_mcp_lib::run()
}
