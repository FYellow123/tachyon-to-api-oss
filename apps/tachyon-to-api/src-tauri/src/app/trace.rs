//! The trace log's switch (trace.rs): what is brought into the day's folder, and when (as the
//! switch goes on, every minute, as it goes off, and when the app quits).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Manager};

use app_shared::knowledge::protocol::Tell;

use super::{publish, App};
use crate::clients::Places;
use crate::status::TraceStatus;
use crate::trace::{self, Source};

const COLLECT_EVERY: Duration = Duration::from_secs(60);

/// Counts the times the switch went on: a loop of an earlier time ends.
static RUN: AtomicU64 = AtomicU64::new(0);

/// The switch in the settings. On: for this run of the app only (the next start has it off).
pub(crate) async fn set_trace(app: &AppHandle, enabled: bool) -> Result<(), crate::problem::Problem> {
    let state = app.state::<App>();
    state.ensure_running()?;
    if enabled == trace::enabled() {
        return Ok(());
    }
    if enabled {
        let folder = trace::start(&state.paths.log_dir.join(trace::FOLDER))?;
        state.proxy.keep_dumps(true);
        state.tell_knowledge(&Tell::Trace { on: true });
        log::info!("the trace log is on: {}", folder.display());
        let run = RUN.fetch_add(1, Ordering::SeqCst) + 1;
        tauri::async_runtime::spawn(collect_loop(app.clone(), run));
    } else {
        collect(app).await;
        log::info!("the trace log is off");
        state.proxy.keep_dumps(false);
        state.tell_knowledge(&Tell::Trace { on: false });
        trace::stop();
    }
    show(app);
    Ok(())
}

/// The app is quitting: bring in what the clients wrote last.
pub(super) async fn finish(app: &AppHandle) {
    if trace::enabled() {
        collect(app).await;
        log::info!("the trace log ends with the app");
        trace::stop();
    }
}

fn show(app: &AppHandle) {
    let folder = trace::day_folder().map(|folder| folder.display().to_string());
    app.state::<App>().status().trace = TraceStatus { enabled: trace::enabled(), folder };
    publish(app);
}

async fn collect_loop(app: AppHandle, run: u64) {
    let state = app.state::<App>();
    loop {
        collect(&app).await;
        tokio::time::sleep(COLLECT_EVERY).await;
        if !trace::enabled() || RUN.load(Ordering::SeqCst) != run || !state.running() {
            return;
        }
        show(&app); // after midnight the folder is the new day's
    }
}

/// Copy what was written today into the day's folder.
async fn collect(app: &AppHandle) {
    let Some(folder) = trace::day_folder() else { return };
    let state = app.state::<App>();
    let mut places = vec![
        Source { from: state.paths.dumps.clone(), to: "app/dumps", below: None },
        Source { from: state.paths.requests.clone(), to: "app/requests", below: None },
    ];
    if let Some(user) = Places::for_user() {
        places.extend(client_logs(&user));
    }
    let copied = tauri::async_runtime::spawn_blocking(move || trace::collect(&places, &folder, trace::midnight())).await.unwrap_or(0);
    if copied > 0 {
        log::debug!("trace log: {copied} file(s) brought in");
    }
}

/// Where the clients write their logs (2026-11-12: Claude Code 2.1.322, OpenCode 2.2.7; 2026-12-22:
/// Codex 0.179 on Windows; 2026-12-24: the folder of the OpenCode 2.6.7 desktop app on macOS, the
/// other macOS places are not checked).
/// - Claude Code: `debug/<session>.txt` (written only by `claude --debug`), the sessions'
///   transcripts in `projects/<folder>/<session>.jsonl`, and its MCP servers' logs in
///   `<cache>/claude-cli-nodejs/<folder>/mcp-logs-<server>/`.
/// - Codex: `log/`, and the conversations in `sessions/<year>/<month>/<day>/`.
/// - OpenCode: `<data>/opencode/log/`, and the desktop app's `logs/<start>/`.
///
/// Never their settings, credentials or databases.
fn client_logs(places: &Places) -> Vec<Source> {
    let mut found = vec![
        Source { from: places.claude_dir.join("debug"), to: "claude-code/debug", below: None },
        Source { from: places.claude_dir.join("projects"), to: "claude-code/projects", below: None },
        Source { from: places.codex_dir.join("log"), to: "codex/log", below: None },
        Source { from: places.codex_dir.join("sessions"), to: "codex/sessions", below: None },
        Source { from: places.xdg_data.join("opencode").join("log"), to: "opencode/log", below: None },
    ];
    let library = places.home.join("Library");
    let (cache, desktop) = if cfg!(target_os = "macos") {
        // The desktop app's folder since 2.6, and the one before.
        let logs = library.join("Logs");
        (Some(library.join("Caches")), vec![logs.join("opencode-rune.stable"), logs.join("ai.opencode.desktop")])
    } else {
        let logs = places.app_data.as_ref().map(|roaming| roaming.join("ai.opencode.desktop").join("logs"));
        (places.local_app_data.clone(), logs.into_iter().collect())
    };
    if let Some(cache) = cache {
        found.push(Source { from: cache.join("claude-cli-nodejs"), to: "claude-code/mcp-logs", below: Some("mcp-logs-") });
    }
    for desktop in desktop {
        found.push(Source { from: desktop, to: "opencode/desktop-logs", below: None });
    }
    found
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn the_opencode_desktop_apps_logs_by_its_new_name_and_the_old_one() {
        let places = Places::under(std::path::Path::new("/tta"));
        let logs = places.home.join("Library").join("Logs");
        let desktop: Vec<_> = client_logs(&places).into_iter().filter(|s| s.to == "opencode/desktop-logs").map(|s| s.from).collect();
        assert_eq!(desktop, [logs.join("opencode-rune.stable"), logs.join("ai.opencode.desktop")]);
    }
}
