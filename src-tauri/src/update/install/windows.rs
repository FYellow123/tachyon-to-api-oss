//! Windows: the app's side of an update (`hand_over` to the update process, and what an app that
//! starts meanwhile does); the update process itself is process.rs.

mod process;

use std::fs::{self, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use super::ARG;
use crate::watchdog::detached_spawn;

pub use process::main;

/// tauri.conf.json's identifier: the folder of the app's files under %LOCALAPPDATA%.
const IDENTIFIER: &str = "io.github.fyellow123.tachyon-to-api";
/// For the update process to take its lock after the app started it.
const HAND_OVER_LIMIT: Duration = Duration::from_secs(10);

/// Set at startup when the last update handed to the update process did not arrive.
static PLAIN: AtomicBool = AtomicBool::new(false);

/// The update process's files.
struct Files {
    dir: PathBuf,
    /// The copy of the app's exe that runs as the update process.
    copy: PathBuf,
    /// The NSIS installer.
    setup: PathBuf,
    /// Locked by the update process while the installer may run.
    lock: PathBuf,
    /// Left by an app that was started meanwhile: show the progress, then start the app.
    show: PathBuf,
    /// There while the update process waits for the app it started to come up.
    starting: PathBuf,
    /// Beside `dir`: the version handed to the update process, until the app runs as it.
    attempt: PathBuf,
}

impl Files {
    fn at(dir: PathBuf) -> Self {
        Self {
            copy: dir.join("tachyon-to-api-updater.exe"),
            setup: dir.join("setup.exe"),
            lock: dir.join("lock"),
            show: dir.join("show"),
            starting: dir.join("starting"),
            attempt: dir.with_file_name("update-attempt"),
            dir,
        }
    }

    /// The environment, not Tauri's paths: the app looks here before Tauri is set up.
    fn for_user() -> Option<Self> {
        let local = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())?;
        Some(Self::at(PathBuf::from(local).join(IDENTIFIER).join("updater")))
    }
}

/// Whether an update process holds its lock. A shared lock, so that two that ask do not
/// take each other for it.
fn locked(lock: &Path) -> bool {
    match OpenOptions::new().read(true).open(lock) {
        Ok(file) => matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)),
        Err(_) => false,
    }
}

/// Whether an update is being installed right now: an app that is starting must not run
/// (the installer would end it, or could not replace its exe).
pub fn in_progress() -> bool {
    Files::for_user().is_some_and(|files| locked(&files.lock))
}

/// Ask the update process to show its progress and to start the app when it is done: the
/// user started the app while the update was being installed.
pub fn request_show() {
    if let Some(files) = Files::for_user().filter(|files| files.dir.is_dir()) {
        let _ = fs::write(&files.show, b"");
    }
}

/// Whether to install the plain way (the updater plugin starts the installer, with its own
/// progress bar): the last hand-over did not bring the new version.
pub fn plain() -> bool {
    PLAIN.load(Ordering::SeqCst)
}

/// At startup: tell the update process that started this app that it is up, see whether the
/// last hand-over arrived, and clear its files away.
pub fn started(version: &str) {
    let Some(files) = Files::for_user() else { return };
    let _ = fs::remove_file(&files.starting);
    if let Ok(attempt) = fs::read_to_string(&files.attempt) {
        let _ = fs::remove_file(&files.attempt);
        if attempt.trim() == version {
            log::info!("updated to {version}");
        } else {
            log::warn!("update {} was not installed: the next one is installed the plain way", attempt.trim());
            PLAIN.store(true, Ordering::SeqCst);
        }
    }
    if files.dir.exists() {
        // The update process is still ending: its exe cannot be deleted before it has.
        std::thread::spawn(move || {
            for _ in 0..5 {
                if locked(&files.lock) || fs::remove_dir_all(&files.dir).is_ok() {
                    return;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    }
}

/// In the app, quitting: leave the installer to the update process. When this returns Ok the
/// update process holds its lock, and the app can exit.
pub fn hand_over(installer: &[u8], version: &str, show: bool, lang: &str, log_file: &Path) -> Result<(), String> {
    let files = Files::for_user().ok_or("LOCALAPPDATA is not set")?;
    let exe = std::env::current_exe().map_err(|e| format!("cannot find the app's exe: {e}"))?;
    let _ = fs::remove_dir_all(&files.dir);
    let write = |what: &str, result: std::io::Result<()>| result.map_err(|e| format!("cannot write {what}: {e}"));
    write("the update folder", fs::create_dir_all(&files.dir))?;
    write("the copy of the app", fs::copy(&exe, &files.copy).map(|_| ()))?;
    write("the installer", fs::write(&files.setup, installer))?;
    let _ = fs::write(&files.attempt, version);
    let mut command = Command::new(&files.copy);
    command
        .arg(ARG)
        .arg(&files.dir)
        .arg(version)
        .arg(&exe)
        .arg(lang)
        .arg(log_file)
        .arg(if show { "show" } else { "quiet" })
        .current_dir(&files.dir) // not the install folder
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut process = detached_spawn(&mut command).map_err(|e| format!("cannot start the update process: {e}"))?;
    // Until it holds the lock, a start of the app still comes to this instance (app.rs
    // `second_start`).
    let started = Instant::now();
    while !locked(&files.lock) {
        let ended = process.try_wait().ok().flatten();
        if ended.is_some() || started.elapsed() > HAND_OVER_LIMIT {
            let _ = process.kill();
            let _ = fs::remove_file(&files.attempt);
            return Err(match ended {
                Some(status) => format!("the update process ended at once ({status})"),
                None => "the update process did not start in time".into(),
            });
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    log::info!("update {version} handed to the update process (pid {})", process.id());
    Ok(())
}

/// What tells a replaced file from the one before: the installer gives a file its build time.
fn stamp(file: &Path) -> Option<(u64, SystemTime)> {
    let metadata = fs::metadata(file).ok()?;
    Some((metadata.len(), metadata.modified().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    #[test]
    fn the_identifier_is_the_apps() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../../../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], IDENTIFIER);
    }

    #[test]
    fn the_lock_is_seen_while_it_is_held() {
        let dir = std::env::temp_dir().join(format!("tta-update-lock-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let files = Files::at(dir.join("updater"));
        fs::create_dir_all(&files.dir).unwrap();
        assert!(!locked(&files.lock)); // no file
        let lock = File::create(&files.lock).unwrap();
        lock.lock().unwrap();
        assert!(locked(&files.lock));
        assert!(locked(&files.lock)); // asking does not take it
        drop(lock);
        assert!(!locked(&files.lock));
        assert_eq!(files.attempt, dir.join("update-attempt"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_replaced_file_has_another_stamp() {
        let file = std::env::temp_dir().join(format!("tta-update-stamp-{}", uuid::Uuid::new_v4()));
        assert_eq!(stamp(&file), None);
        fs::write(&file, b"one").unwrap();
        let before = stamp(&file);
        assert_eq!(stamp(&file), before);
        fs::write(&file, b"longer").unwrap();
        assert_ne!(stamp(&file), before);
        fs::remove_file(&file).unwrap();
    }
}
