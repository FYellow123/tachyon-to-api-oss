use super::*;
use crate::testing::temp_dir;
use std::time::Duration;

#[test]
fn only_this_apps_lines_go_below_info() {
    use log::LevelFilter::{Debug, Info, Trace};
    assert_eq!(limit("tachyon_to_api_lib::net"), Trace);
    assert_eq!(limit("tachyon_to_api"), Trace);
    assert_eq!(limit("tauri_runtime_wry"), Debug);
    assert_eq!(limit("wry::webview2"), Debug);
    assert_eq!(limit("tao"), Debug);
    // The HTTP crates write headers below info.
    for target in ["hyper::proto::h1", "h2::codec", "reqwest::connect", "rustls::client", "tungstenite::protocol", "taoism"] {
        assert_eq!(limit(target), Info, "{target}");
    }
}

#[test]
fn day_folders_older_than_a_week_are_deleted() {
    let root = temp_dir("trace-prune");
    for name in ["2026-11-12", "2026-11-06", "2026-11-05", "2026-10-01", "notes"] {
        std::fs::create_dir_all(root.join(name).join("app")).unwrap();
    }
    let today = NaiveDate::from_ymd_opt(2026, 11, 12).unwrap();
    assert_eq!(prune(&root, today), 2);
    let mut left: Vec<String> = std::fs::read_dir(&root).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    left.sort();
    assert_eq!(left, ["2026-11-06", "2026-11-12", "notes"]);
    assert_eq!(prune(&root.join("missing"), today), 0);
}

#[test]
fn todays_files_are_copied_once() {
    let root = temp_dir("trace-collect");
    let (logs, cache, folder) = (root.join("logs"), root.join("cache"), root.join("day"));
    let put = |path: PathBuf, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    put(logs.join("a.log"), "today");
    put(logs.join("project").join("session.jsonl"), "{}");
    put(cache.join("project").join("mcp-logs-rider").join("1.txt"), "mcp");
    put(cache.join("project").join("other").join("big.bin"), "cache");
    put(cache.join("top.txt"), "not below an mcp-logs folder");
    let sources = [
        Source { from: logs.clone(), to: "client/logs", below: None },
        Source { from: cache.clone(), to: "client/mcp", below: Some("mcp-logs-") },
        Source { from: root.join("missing"), to: "client/none", below: None },
    ];
    let since = SystemTime::now() - Duration::from_secs(3600);
    assert_eq!(collect(&sources, &folder, since), 3);
    assert_eq!(std::fs::read_to_string(folder.join("client/logs/project/session.jsonl")).unwrap(), "{}");
    assert_eq!(std::fs::read_to_string(folder.join("client/mcp/project/mcp-logs-rider/1.txt")).unwrap(), "mcp");
    assert!(!folder.join("client/mcp/project/other").exists() && !folder.join("client/mcp/top.txt").exists());
    // Nothing changed: nothing is copied again; a file that grew is.
    assert_eq!(collect(&sources, &folder, since), 0);
    put(logs.join("a.log"), "today, and more");
    assert_eq!(collect(&sources, &folder, since), 1);
    assert_eq!(std::fs::read_to_string(folder.join("client/logs/a.log")).unwrap(), "today, and more");
    // Files of earlier days stay where they are.
    assert_eq!(collect(&sources, &root.join("tomorrow"), SystemTime::now() + Duration::from_secs(3600)), 0);
}

#[test]
fn lines_go_to_the_days_file_while_it_is_on() {
    let root = temp_dir("trace-lines");
    assert!(day_folder().is_none());
    let folder = start(&root).unwrap();
    assert_eq!(day_folder().as_deref(), Some(folder.as_path()));
    let metadata = |target: &'static str, level| log::Metadata::builder().target(target).level(level).build();
    assert!(takes(&metadata("tachyon_to_api_lib::net", log::Level::Trace)));
    assert!(!takes(&metadata("hyper::proto", log::Level::Debug)));
    write(&log::Record::builder().args(format_args!("[one] line")).build());
    stop();
    assert!(!takes(&metadata("tachyon_to_api_lib::net", log::Level::Info)));
    write(&log::Record::builder().args(format_args!("[two] after it was switched off")).build());
    assert_eq!(std::fs::read_to_string(folder.join("app").join(LOG_FILE)).unwrap(), "[one] line\n");
}
