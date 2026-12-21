//! The watchdog: a hidden second copy of the app that cleans up after it if it is killed.
//!
//! When the app quits normally it restores the client configs and deletes its Tachyon chats
//! itself. When it is killed (Task Manager, a crash), nothing in it runs anymore, so at start it
//! launches this copy, which waits for the app's process to end, restores the configs, deletes
//! the files the MCP read tool saved (copies of company files), and then deletes the chats the
//! app left behind (pre-created ones, attachment holders) after a silent login in a hidden
//! window. If that login fails, the next start deletes them.
//!
//! The watchdog must not be the app's child: ending an app "with its children" (Task Manager's
//! End task, an IDE's stop button, `taskkill /T`; they follow the parent process ids) would end it
//! too. So the app starts a launcher, which starts the watchdog and exits at once.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use tauri::{Manager, RunEvent};

use crate::config::Config;
use crate::login::WebviewLogin;
use crate::tachyon::{Settings, StateFiles, TabList, TachyonClient};

pub const ARG: &str = "--watchdog";
/// The launcher: starts the watchdog (with the same arguments) and exits.
pub const LAUNCH_ARG: &str = "--watchdog-launch";

/// The files the watchdog works on: the app's, handed over as arguments.
pub struct Paths {
    pub routing_state: PathBuf,
    pub pool_file: PathBuf,
    pub holders_file: PathBuf,
    pub sessions_file: PathBuf,
    /// The folder of the files the MCP read tool saved (knowledge/originals.rs).
    pub originals_dir: PathBuf,
    pub log_file: PathBuf,
}

/// The arguments after `--watchdog` / `--watchdog-launch`, in the order they are passed.
const USAGE: &str = "<pid> <routing state> <pool file> <holders file> <sessions file> <originals folder> <log file>";

impl Paths {
    /// The watchdog's arguments for the app with this pid.
    fn to_args(&self, pid: u32) -> Vec<std::ffi::OsString> {
        let files = [&self.routing_state, &self.pool_file, &self.holders_file, &self.sessions_file, &self.originals_dir, &self.log_file];
        std::iter::once(pid.to_string().into()).chain(files.map(|file| file.clone().into_os_string())).collect()
    }

    /// The app's pid and its files, from arguments made by `to_args`.
    fn from_args(args: &[String]) -> Option<(u32, Self)> {
        let [pid, routing_state, pool_file, holders_file, sessions_file, originals_dir, log_file] = args else { return None };
        let paths = Paths {
            routing_state: routing_state.into(),
            pool_file: pool_file.into(),
            holders_file: holders_file.into(),
            sessions_file: sessions_file.into(),
            originals_dir: originals_dir.into(),
            log_file: log_file.into(),
        };
        Some((pid.parse().ok()?, paths))
    }
}

/// Launch the watchdog for this process (through the launcher, see above).
pub fn spawn(paths: &Paths) {
    let started = std::env::current_exe().and_then(|exe| {
        let mut command = Command::new(exe);
        command
            .arg(LAUNCH_ARG)
            .args(paths.to_args(std::process::id()))
            .stdin(Stdio::null())
            .stdout(Stdio::piped()) // the watchdog's pid
            .stderr(Stdio::null());
        detached_spawn(&mut command)
    });
    let mut launcher = match started {
        Ok(launcher) => launcher,
        Err(e) => {
            log::warn!("could not start the watchdog: {e}");
            return;
        }
    };
    // Not in the startup's way; and the launcher must be waited for (no zombie on Unix).
    std::thread::spawn(move || {
        let mut line = String::new();
        // One line only: the watchdog may hold on to the pipe (Windows lets it inherit the handle).
        if let Some(out) = launcher.stdout.take() {
            let _ = BufReader::new(out).read_line(&mut line);
        }
        let status = launcher.wait();
        match (line.trim().parse::<u32>(), status) {
            (Ok(pid), _) => log::info!("watchdog started (pid {pid})"),
            (Err(_), Ok(status)) => log::warn!("could not start the watchdog: the launcher ended with {status}"),
            (Err(_), Err(e)) => log::warn!("could not start the watchdog: {e}"),
        }
    });
}

/// The launcher: `--watchdog-launch <the watchdog's arguments>`. Prints the watchdog's pid.
pub fn launch_main(args: &[String]) {
    if Paths::from_args(args).is_none() {
        eprintln!("usage: {LAUNCH_ARG} {USAGE}");
        std::process::exit(2);
    }
    let started = std::env::current_exe().and_then(|exe| {
        let mut command = Command::new(exe);
        command.arg(ARG).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        detached_spawn(&mut command)
    });
    match started {
        Ok(watchdog) => println!("{}", watchdog.id()),
        Err(_) => std::process::exit(1),
    }
}

#[cfg(windows)]
pub(crate) fn detached_spawn(command: &mut Command) -> std::io::Result<Child> {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    // Outside the app's job object when the job allows it, so ending the job spares the watchdog.
    let flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    command.creation_flags(flags | CREATE_BREAKAWAY_FROM_JOB).spawn().or_else(|_| command.creation_flags(flags).spawn())
}

#[cfg(unix)]
pub(crate) fn detached_spawn(command: &mut Command) -> std::io::Result<Child> {
    use std::os::unix::process::CommandExt;
    command.process_group(0).spawn() // not stopped with the terminal's process group
}

/// The watchdog process: `--watchdog` and the arguments of `Paths::to_args`.
pub fn main(args: &[String]) {
    let Some((pid, paths)) = Paths::from_args(args) else {
        eprintln!("usage: {ARG} {USAGE}");
        std::process::exit(2);
    };
    let _ = log::set_boxed_logger(Box::new(FileLogger::new(paths.log_file)))
        .map(|()| log::set_max_level(log::LevelFilter::Info));
    wait_for_exit(pid);
    log::info!("watchdog: the app (pid {pid}) has exited");
    if let Some(router) = crate::routing::Router::for_user(paths.routing_state) {
        router.restore(None);
    }
    crate::knowledge::clear_originals(&paths.originals_dir);
    // What the app listed for this case (tachyon/tabs.rs).
    let lists = vec![
        TabList::new(Some(paths.pool_file), TabList::POOLED),
        TabList::new(Some(paths.holders_file), TabList::HOLDERS),
        TabList::new(Some(paths.sessions_file), TabList::KEPT),
    ];
    let leftovers: usize = lists.iter().map(|list| list.read().len()).sum();
    if leftovers > 0 {
        log::info!("watchdog: deleting {leftovers} leftover Tachyon chat(s)");
        delete_leftovers(lists);
    }
}

/// In the watchdog: log in silently and delete the chats a killed app left behind.
fn delete_leftovers(lists: Vec<TabList>) {
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let finished = done.clone();
    let app = tauri::Builder::default()
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let handle = app.handle().clone();
            let config_path = app.path().app_config_dir()?.join("config.toml");
            let cfg = Config::load(&config_path).unwrap_or_default();
            let auth = Arc::new(WebviewLogin::new(handle.clone(), &cfg).silent_only());
            // It only deletes chats: it makes none ahead and needs no section for new ones.
            let tachyon = TachyonClient::new(Settings::from_config(&cfg, StateFiles::default()), auth)?;
            let lists = lists.clone();
            tauri::async_runtime::spawn(async move {
                match tachyon.me().await {
                    Ok(_) => {
                        for list in &lists {
                            list.delete_all(&tachyon).await;
                        }
                    }
                    Err(e) => log::warn!("watchdog: silent login failed ({e}); the next start deletes the leftover chats"),
                }
                finished.store(true, Ordering::SeqCst);
                handle.exit(0);
            });
            Ok(())
        })
        .build(crate::context())
        .expect("error while building the watchdog");
    app.run(move |_, event| {
        // Closing the hidden login window must not end the cleanup.
        if let RunEvent::ExitRequested { api, .. } = event && !done.load(Ordering::SeqCst) {
            api.prevent_exit();
        }
    });
}

#[cfg(windows)]
fn wait_for_exit(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE};
    // SAFETY: plain Win32 calls on a handle this function owns; a null handle means the process
    // is already gone.
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !handle.is_null() {
            WaitForSingleObject(handle, INFINITE);
            CloseHandle(handle);
        }
    }
}

#[cfg(unix)]
fn wait_for_exit(pid: u32) {
    use nix::sys::signal::kill;
    use nix::unistd::Pid;
    let Ok(pid) = i32::try_from(pid).map(Pid::from_raw) else { return };
    // No signal: only checks that the process exists.
    while kill(pid, None).is_ok() {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

/// Appends to the app's log file (the app has exited, so nothing else writes to it).
pub(crate) struct FileLogger {
    path: PathBuf,
    lock: Mutex<()>,
}

impl FileLogger {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path, lock: Mutex::new(()) }
    }
}

impl log::Log for FileLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Info && metadata.target().starts_with("tachyon_to_api")
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let now = chrono::Local::now().format("[%Y-%m-%d][%H:%M:%S]");
        let line = format!("{now}[{}][{}] {}\n", record.level(), record.target(), record.args());
        let _guard = self.lock.lock();
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&self.path) {
            let _ = file.write_all(line.as_bytes());
        }
    }

    fn flush(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arguments_carry_the_pid_and_every_file() {
        let paths = Paths {
            routing_state: "a b/routing-state.json".into(),
            pool_file: "pool.json".into(),
            holders_file: "holders.json".into(),
            sessions_file: "sessions.json".into(),
            originals_dir: "local data/originals".into(),
            log_file: "app.log".into(),
        };
        let args: Vec<String> = paths.to_args(4711).into_iter().map(|arg| arg.into_string().unwrap()).collect();
        let (pid, back) = Paths::from_args(&args).unwrap();
        assert_eq!(pid, 4711);
        let files = |p: &Paths| {
            let files = [&p.routing_state, &p.pool_file, &p.holders_file, &p.sessions_file, &p.originals_dir, &p.log_file];
            files.map(Clone::clone)
        };
        assert_eq!(files(&back), files(&paths));
        assert!(Paths::from_args(&args[1..]).is_none());
        assert!(Paths::from_args(&["x".to_string(), args[1..].join(" ")]).is_none());
    }
}
