//! The update process (`--install-update`): a copy of the app's exe that runs the NSIS installer
//! silently, shows the progress window when it is wanted, and starts the new version.

use std::fs::{self, File};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, RunEvent, WebviewWindow, WindowEvent};

use super::{stamp, Files};
use app_shared::problem::Problem;
use crate::update::install::{progress_window, show_stage, Stage, ARG};
use crate::process::{detached_spawn, FileLogger};

const TICK: Duration = Duration::from_millis(200);
/// The installer takes a few seconds; one that is still there after this long is stuck.
const INSTALLER_LIMIT: Duration = Duration::from_secs(300);

/// For the new version to come up before the progress window closes anyway.
const START_LIMIT: Duration = Duration::from_secs(15);
/// For the user to read why the update failed.
const FAILED_LIMIT: Duration = Duration::from_secs(120);

/// The update process: `--install-update <folder> <version> <app exe> <language> <log file>
/// show|quiet`.
pub fn main(args: &[String]) {
    let [dir, version, app_exe, lang, log_file, mode] = args else {
        eprintln!("usage: {ARG} <folder> <version> <app exe> <language> <log file> show|quiet");
        std::process::exit(2);
    };
    let _ = log::set_boxed_logger(Box::new(FileLogger::new(log_file.into()))).map(|()| log::set_max_level(log::LevelFilter::Info));
    let files = Files::at(dir.into());
    // lock(), not try_lock(): the app asking whether the lock is held holds it for a moment.
    let lock = match File::create(&files.lock).and_then(|file| file.lock().map(|()| file)) {
        Ok(lock) => lock,
        Err(e) => {
            log::error!("update process: cannot lock {} ({e})", files.lock.display());
            std::process::exit(1);
        }
    };
    let job = Job { files, version: version.clone(), app_exe: app_exe.into(), lang: lang.clone() };
    let show = mode == "show";
    let done = Arc::new(AtomicBool::new(false));
    let finished = done.clone();
    let app = tauri::Builder::default()
        .manage(Dismissed::default())
        .invoke_handler(tauri::generate_handler![dismiss_update_window])
        .setup(move |app| {
            let window = if show { open_window(app, &job) } else { None };
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let code = job.run(&handle, lock, show, window);
                finished.store(true, Ordering::SeqCst);
                handle.exit(code);
            });
            Ok(())
        })
        .build((crate::about().context)())
        .expect("error while building the update process");
    app.run(move |_, event| match event {
        // No window (a quiet install), or Alt+F4 on the progress: the install goes on.
        RunEvent::ExitRequested { api, .. } if !done.load(Ordering::SeqCst) => api.prevent_exit(),
        RunEvent::WindowEvent { event: WindowEvent::CloseRequested { api, .. }, .. } if !done.load(Ordering::SeqCst) => {
            api.prevent_close();
        }
        _ => {}
    });
}

/// Set by the button of the failed state.
#[derive(Default)]
struct Dismissed(AtomicBool);

#[tauri::command]
fn dismiss_update_window(dismissed: tauri::State<'_, Dismissed>) {
    dismissed.0.store(true, Ordering::SeqCst);
}

struct Job {
    files: Files,
    version: String,
    app_exe: PathBuf,
    lang: String,
}

/// The progress window, once it is wanted.
struct Progress<'a> {
    app: &'a AppHandle,
    job: &'a Job,
    /// The user asked to restart, or started the app during the install: the progress is
    /// shown, and the app is started afterwards.
    wanted: bool,
    window: Option<WebviewWindow>,
}

impl Progress<'_> {
    /// Called while waiting: open the window once it is wanted, and keep its page told.
    fn show(&mut self, stage: &Stage) {
        if !self.wanted && self.job.files.show.exists() {
            log::info!("update process: the app was started meanwhile; showing the progress");
            self.wanted = true;
            self.window = open_window(self.app, self.job);
        }
        if let Some(window) = &self.window {
            show_stage(window, stage);
        }
    }
}

fn open_window<M: Manager<tauri::Wry>>(manager: &M, job: &Job) -> Option<WebviewWindow> {
    progress_window(manager, &job.version, &job.lang)
        .inspect_err(|e| log::warn!("update process: cannot show the progress ({e})"))
        .ok()
}

impl Job {
    /// Returns the process's exit code.
    fn run(&self, app: &AppHandle, lock: File, wanted: bool, window: Option<WebviewWindow>) -> i32 {
        log::info!("update process: installing {}", self.version);
        let mut progress = Progress { app, job: self, wanted, window };
        let result = self.install(&mut progress);
        let _ = fs::remove_file(&self.files.setup);
        // From here on an app that is started runs: the installer is gone.
        drop(lock);
        // One that saw the lock a moment ago is leaving its request now.
        std::thread::sleep(TICK);
        match result {
            Ok(()) => {
                log::info!("update process: {} is installed", self.version);
                progress.show(&Stage::Starting);
                if progress.wanted {
                    self.start_app(&mut progress);
                }
                0
            }
            Err(error) => {
                log::error!("update process: {} was not installed: {error}", self.version);
                let stage = Stage::Failed { error };
                progress.show(&stage);
                if progress.window.is_some() {
                    self.report_failure(&mut progress, &stage);
                } else if progress.wanted {
                    self.start_app(&mut progress); // the version that is installed
                }
                1
            }
        }
    }

    fn install(&self, progress: &mut Progress) -> Result<(), Problem> {
        let before = stamp(&self.app_exe);
        self.run_installer(progress)?;
        if stamp(&self.app_exe) != before {
            return Ok(());
        }
        // The installer skips a file it cannot write, silently: the exe was in use for a
        // moment (an app that was started and left again).
        log::warn!("update process: the installer left the app's exe as it was; running it once more");
        std::thread::sleep(Duration::from_secs(1));
        self.run_installer(progress)?;
        if stamp(&self.app_exe) != before {
            Ok(())
        } else {
            Err(Problem::new("installer.not_replaced"))
        }
    }

    /// /S: no window of its own. /UPDATE: keep the shortcuts as they are. The app is started
    /// from here, not by the installer (no /R).
    fn run_installer(&self, progress: &mut Progress) -> Result<(), Problem> {
        let mut installer = Command::new(&self.files.setup)
            .args(["/S", "/UPDATE"])
            .spawn()
            .map_err(|e| Problem::new("installer.start").because(e))?;
        let started = Instant::now();
        loop {
            match installer.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(status)) => return Err(Problem::new("installer.exit").because(status)),
                Ok(None) => {}
                Err(e) => return Err(Problem::new("installer.wait").because(e)),
            }
            if started.elapsed() > INSTALLER_LIMIT {
                let _ = installer.kill();
                return Err(Problem::new("installer.timeout").arg("seconds", INSTALLER_LIMIT.as_secs()));
            }
            progress.show(&Stage::Installing);
            std::thread::sleep(TICK);
        }
    }

    /// Start the app and keep the progress until its window is there (the app removes
    /// `starting` when it is set up).
    fn start_app(&self, progress: &mut Progress) {
        let _ = fs::write(&self.files.starting, b"");
        let _ = fs::remove_file(&self.files.show);
        let mut command = Command::new(&self.app_exe);
        if let Some(folder) = self.app_exe.parent() {
            command.current_dir(folder);
        }
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Err(e) = detached_spawn(&mut command) {
            log::error!("update process: cannot start {} ({e})", self.app_exe.display());
            return;
        }
        let started = Instant::now();
        while self.files.starting.exists() && started.elapsed() < START_LIMIT {
            progress.show(&Stage::Starting);
            std::thread::sleep(TICK);
        }
    }

    /// Show why, until the user presses the button (which starts the app that is installed).
    fn report_failure(&self, progress: &mut Progress, stage: &Stage) {
        let dismissed = progress.app.state::<Dismissed>();
        let started = Instant::now();
        while !dismissed.0.load(Ordering::SeqCst) && started.elapsed() < FAILED_LIMIT {
            progress.show(stage);
            std::thread::sleep(TICK);
        }
        if dismissed.0.load(Ordering::SeqCst) && self.app_exe.exists() {
            self.start_app(progress);
        }
    }
}
