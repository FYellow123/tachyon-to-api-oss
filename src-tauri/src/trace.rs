//! The trace log (Settings → Advanced, the user's wish of 2026-11-12): while it is on, the day's
//! folder `<logs>/tracelog/<YYYY-MM-DD>/` gets
//! - `app/tachyon-to-api-trace.log`: this app's log at trace level (other crates: see `limit`),
//! - copies of what was written today elsewhere: the requests' full prompts and raw outputs
//!   (the debug dumps, written while trace is on), the request log, and the logs of Claude Code
//!   and OpenCode with Claude Code's session transcripts (app/trace.rs names the places).
//!
//! It is on for this run of the app only, and folders older than a week are deleted. The folder
//! holds what the user typed and their code: it stays on this PC. Cookies and tokens are never
//! logged, at any level (only this app's own lines go below info, and they name no secrets).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::SystemTime;

use chrono::{Local, NaiveDate};

/// Under the app's log folder.
pub const FOLDER: &str = "tracelog";
const LOG_FILE: &str = "tachyon-to-api-trace.log";
/// A day's folder is kept this many days.
const KEEP_DAYS: i64 = 7;
/// Larger files are not copied (nothing a log should be).
const LARGEST: u64 = 200 * 1024 * 1024;
/// How deep below a source folder files are looked for.
const DEEPEST: usize = 5;

static ON: AtomicBool = AtomicBool::new(false);
static SINK: Mutex<Option<Sink>> = Mutex::new(None);

/// Where the trace lines go: today's file, opened anew when the day changes.
struct Sink {
    root: PathBuf,
    day: String,
    file: File,
}

/// A place whose files of today are copied into the day's folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub from: PathBuf,
    /// The folder under the day's folder, e.g. "claude-code/projects".
    pub to: &'static str,
    /// Only files below a folder whose name starts like this (Claude Code keeps its MCP logs
    /// in `mcp-logs-<server>` folders, next to caches).
    pub below: Option<&'static str>,
}

pub fn enabled() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Switch the trace log on: the day's folder under `root` (made now), old days deleted.
pub fn start(root: &Path) -> Result<PathBuf, crate::problem::Problem> {
    prune(root, Local::now().date_naive());
    let sink = open(root).map_err(|e| crate::problem::Problem::new("trace.write").arg("path", root.display()).because(e))?;
    let folder = root.join(&sink.day);
    *SINK.lock().unwrap_or_else(|e| e.into_inner()) = Some(sink);
    ON.store(true, Ordering::Relaxed);
    log::set_max_level(log::LevelFilter::Trace);
    Ok(folder)
}

pub fn stop() {
    ON.store(false, Ordering::Relaxed);
    log::set_max_level(log::LevelFilter::Info);
    *SINK.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Today's folder while the trace log is on (after midnight: the new day's).
pub fn day_folder() -> Option<PathBuf> {
    let root = SINK.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.root.clone();
    let folder = root.join(today());
    std::fs::create_dir_all(&folder).ok()?;
    Some(folder)
}

fn today() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

fn open(root: &Path) -> std::io::Result<Sink> {
    let day = today();
    let folder = root.join(&day).join("app");
    std::fs::create_dir_all(&folder)?;
    let file = OpenOptions::new().create(true).append(true).open(folder.join(LOG_FILE))?;
    Ok(Sink { root: root.to_path_buf(), day, file })
}

/// What the trace log takes: the logger's filter for its file (see lib.rs).
pub fn takes(metadata: &log::Metadata) -> bool {
    enabled() && metadata.level() <= limit(metadata.target())
}

/// This app's own lines down to trace; the window's libraries to debug; every other crate as
/// in the usual log. The HTTP crates below info write headers, which carry cookies and tokens.
fn limit(target: &str) -> log::LevelFilter {
    let krate = target.split("::").next().unwrap_or(target);
    if krate.starts_with("tachyon_to_api") {
        log::LevelFilter::Trace
    } else if ["tauri", "wry", "tao"].iter().any(|name| krate.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with('_'))) {
        log::LevelFilter::Debug
    } else {
        log::LevelFilter::Info
    }
}

/// The logger's output for the trace file; `record` is the formatted line. Never logs itself.
pub fn write(record: &log::Record) {
    if !enabled() {
        return;
    }
    let mut sink = SINK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(current) = sink.as_mut() else { return };
    if current.day != today() {
        match open(&current.root) {
            Ok(next) => *current = next,
            Err(_) => return,
        }
    }
    let _ = writeln!(current.file, "{}", record.args());
}

/// Delete the day folders older than KEEP_DAYS; other names are left alone. Returns how many.
fn prune(root: &Path, today: NaiveDate) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else { return 0 };
    let mut deleted = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(day) = NaiveDate::parse_from_str(&name, "%Y-%m-%d") else { continue };
        if (today - day).num_days() >= KEEP_DAYS && std::fs::remove_dir_all(entry.path()).is_ok() {
            deleted += 1;
        }
    }
    deleted
}

/// The first moment of today, local time.
pub fn midnight() -> SystemTime {
    let start = Local::now().date_naive().and_hms_opt(0, 0, 0).and_then(|naive| naive.and_local_timezone(Local).earliest());
    start.map_or(SystemTime::UNIX_EPOCH, SystemTime::from)
}

/// Copy the files of `sources` written since `since` into `folder`, keeping their paths below
/// the source. A file that is there already and has not changed is skipped. Returns how many
/// were copied. Blocking: for a blocking thread.
pub fn collect(sources: &[Source], folder: &Path, since: SystemTime) -> usize {
    let mut copied = 0;
    for source in sources {
        let mut files = Vec::new();
        walk(&source.from, &source.from, DEEPEST, &mut files);
        for (path, relative) in files {
            let inside = source.below.is_none_or(|prefix| {
                relative.parent().is_some_and(|parent| parent.components().any(|part| part.as_os_str().to_string_lossy().starts_with(prefix)))
            });
            if inside && copy(&path, &folder.join(source.to).join(&relative), since) {
                copied += 1;
            }
        }
    }
    copied
}

/// The files below `dir` (not through links), with their paths relative to `root`.
fn walk(root: &Path, dir: &Path, depth: usize, files: &mut Vec<(PathBuf, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_dir() && depth > 0 {
            walk(root, &path, depth - 1, files);
        } else if kind.is_file()
            && let Ok(relative) = path.strip_prefix(root)
        {
            files.push((path.clone(), relative.to_path_buf()));
        }
    }
}

/// Copy `from` to `to` when it was written since `since` and `to` is not that already.
fn copy(from: &Path, to: &Path, since: SystemTime) -> bool {
    let Ok(source) = std::fs::metadata(from) else { return false };
    let Ok(written) = source.modified() else { return false };
    if written < since || source.len() > LARGEST {
        return false;
    }
    if let Ok(target) = std::fs::metadata(to)
        && target.len() == source.len()
        && target.modified().is_ok_and(|copied| copied >= written)
    {
        return false;
    }
    let Some(parent) = to.parent() else { return false };
    std::fs::create_dir_all(parent).is_ok() && std::fs::copy(from, to).is_ok()
}

#[cfg(test)]
mod tests;
