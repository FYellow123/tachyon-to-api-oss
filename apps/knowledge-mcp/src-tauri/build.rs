fn main() {
    // tauri-build embeds the exe and window icons but only watches tauri.conf.json and capabilities/, so without this
    // an incremental build keeps the old icons after `npx tauri icon`.
    println!("cargo:rerun-if-changed=icons");
    tauri_build::build()
}
