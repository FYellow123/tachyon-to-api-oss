//! The clients the proxy routes, as programs: whether and how Claude Code, Codex and
//! OpenCode are installed, and installing / uninstalling them from this app: Claude Code as
//! Anthropic's native CLI, Codex as its CLI or its desktop app, OpenCode as its desktop app.
//!
//! Every way of having a client counts as installed (an npm install, an editor extension, ...),
//! but only the kinds the app installs can be uninstalled here; the others come with the
//! command that uninstalls them.

mod claude;
mod codex;
mod detect;
mod download;
mod launch;
mod opencode;
mod path;
mod places;
#[cfg(windows)]
mod registry;
mod service;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::problem::Problem;
use crate::routing::Client;

/// How long data in use is waited for: OpenCode's background service ends some seconds after the
/// app that was uninstalled while it was open, and Windows deletes no file that is in use.
const DATA_IN_USE: Duration = Duration::from_secs(30);

pub use codex::{codex_own, codex_refuses};
pub use detect::{data_paths, detect, kiro_installed};
pub use launch::launch;
#[cfg(windows)]
pub use launch::{launch_main, LAUNCH_ARG};
pub use places::Places;
pub use service::Service;

/// How a client is installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Claude Code's native install (~/.local/bin + ~/.local/share/claude), and Codex's
    /// standalone one (codex.rs): the app installs them.
    Native,
    /// The OpenCode desktop app, and OpenAI's with Codex in it: the app installs them.
    Desktop,
    Npm,
    Winget,
    Homebrew,
    Scoop,
    Chocolatey,
    /// OpenCode's install script (~/.opencode/bin).
    Script,
    /// Claude Code's or Codex's extension in an editor (VS Code, Cursor, ...).
    Extension,
    /// Found on PATH, origin unknown.
    Other,
}

/// One way the client is installed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Installation {
    pub kind: Kind,
    /// The program, or the folder it is installed in.
    pub path: String,
    pub version: Option<String>,
    /// Extension: the editor ("VS Code", "Cursor", ...).
    pub editor: Option<String>,
    /// The app uninstalls it itself (native installs and desktop apps).
    pub removable: bool,
    /// What uninstalling it deletes (removable ones).
    pub removes: Vec<String>,
    /// The command that uninstalls one of the others, when there is one.
    pub command: Option<String>,
    /// Windows desktop app: the silent uninstaller's command line, and its registry key.
    #[serde(skip)]
    pub(crate) uninstaller: Option<String>,
    #[serde(skip)]
    pub(crate) key: Option<String>,
}

impl Installation {
    fn new(kind: Kind, path: &Path) -> Self {
        Self {
            kind,
            path: path.display().to_string(),
            version: None,
            editor: None,
            removable: matches!(kind, Kind::Native | Kind::Desktop),
            removes: Vec::new(),
            command: None,
            uninstaller: None,
            key: None,
        }
    }
}

/// What an install or uninstall is doing now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Busy {
    Downloading,
    Installing,
    Uninstalling,
}

/// One client for the window (ClientState in src/api.ts): what was found of it on this
/// computer, and what the app is doing to it.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ClientState {
    /// As last looked for (replaced as a whole each time).
    #[serde(flatten)]
    pub found: Found,
    /// An install or uninstall in progress.
    pub busy: Option<Busy>,
    /// Why the last install or uninstall failed (cleared by the next one).
    pub error: Option<crate::problem::Problem>,
}

/// What a look for a client found.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Found {
    /// Empty = not installed.
    pub installations: Vec<Installation>,
    /// The config and history folders/files that exist (what "delete them too" removes).
    pub data: Vec<String>,
    /// What the app can install on this system; with more than one the user picks, the first is
    /// the usual one.
    pub installs: Vec<Kind>,
}

impl Found {
    pub fn installed(&self) -> bool {
        !self.installations.is_empty()
    }
}

impl ClientState {
    pub fn installed(&self) -> bool {
        self.found.installed()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Clients {
    pub claude_code: ClientState,
    pub codex: ClientState,
    pub opencode: ClientState,
}

impl Clients {
    pub fn get(&self, client: Client) -> &ClientState {
        match client {
            Client::ClaudeCode => &self.claude_code,
            Client::Codex => &self.codex,
            Client::Opencode => &self.opencode,
        }
    }

    pub fn get_mut(&mut self, client: Client) -> &mut ClientState {
        match client {
            Client::ClaudeCode => &mut self.claude_code,
            Client::Codex => &mut self.codex,
            Client::Opencode => &mut self.opencode,
        }
    }
}

/// Download progress of an install ("client_progress" event).
#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub client: Client,
    pub received: u64,
    pub total: Option<u64>,
}

/// What an install reports while it runs: bytes received (of the total, if known), then that
/// the download is done and the installer runs.
pub trait Report: Send + Sync {
    fn received(&self, received: u64, total: Option<u64>);
    fn installing(&self);
}

/// What the app can install of the client on this system, the usual one first.
pub fn installs(client: Client) -> Vec<Kind> {
    match client {
        Client::ClaudeCode => claude::platform().map(|_| Kind::Native).into_iter().collect(),
        Client::Codex => codex::installs(),
        Client::Opencode => opencode::asset().map(|_| Kind::Desktop).into_iter().collect(),
    }
}

/// Install the client as one of its `installs`; `work` is a folder for the downloads (the client's own folder in it is
/// emptied afterwards). Returns the version installed.
pub async fn install(client: Client, kind: Kind, http: &reqwest::Client, work: &Path, report: &dyn Report) -> Result<String, Problem> {
    // A folder per client: both can be installed at the same time, and the one that ends first
    // must not delete what the other is still downloading.
    let work = work.join(client.id());
    std::fs::create_dir_all(&work).map_err(|e| Problem::new("file.create").arg("path", work.display()).because(e))?;
    let result = match client {
        Client::ClaudeCode => claude::install(http, &work, report).await,
        Client::Codex => codex::install(kind, http, &work, report).await,
        Client::Opencode => opencode::install(http, &work, report).await,
    };
    clean_work(&work);
    result
}

/// Uninstall the installations the app can remove (`installations` from detect), and with
/// `delete_data` the client's config and history too.
pub async fn uninstall(client: Client, places: &Places, installations: &[Installation], delete_data: bool) -> Result<(), Problem> {
    let removable: Vec<&Installation> = installations.iter().filter(|i| i.removable).collect();
    if removable.is_empty() {
        return Err(Problem::new("clients.not_removable").arg("client", client.label()));
    }
    for installation in removable {
        match installation.kind {
            _ if client == Client::Codex => codex::uninstall(places, installation).await?,
            Kind::Native => claude::uninstall(places)?,
            Kind::Desktop => opencode::uninstall(installation).await?,
            _ => {}
        }
    }
    if delete_data {
        // Not on an async thread: a client's history can be gigabytes of small files.
        let paths = data_paths(client, places);
        tokio::task::spawn_blocking(move || remove_data(&paths, DATA_IN_USE)).await.map_err(Problem::error)??;
    }
    Ok(())
}

/// Delete a client's data, trying again for up to `patience` what a program that is just ending
/// still has open.
fn remove_data(paths: &[PathBuf], patience: Duration) -> Result<(), Problem> {
    let started = Instant::now();
    loop {
        let last = started.elapsed() >= patience;
        // Only a failure that stays is worth a warning.
        match remove_each(paths, if last { log::Level::Warn } else { log::Level::Debug }) {
            Err(_) if !last => std::thread::sleep(Duration::from_millis(500)),
            result => return result,
        }
    }
}

/// Delete files and folders; every one is tried, the first failure is returned.
fn remove_all(paths: &[PathBuf]) -> Result<(), Problem> {
    remove_each(paths, log::Level::Warn)
}

/// As remove_all; `failure`: how a failure is logged.
fn remove_each(paths: &[PathBuf], failure: log::Level) -> Result<(), Problem> {
    let mut first = None;
    for path in paths {
        let removed = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
        match removed {
            Ok(()) => log::info!("deleted {}", path.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                log::log!(failure, "cannot delete {} ({e})", path.display());
                first.get_or_insert(Problem::new("file.delete").arg("path", path.display()).because(e));
            }
        }
    }
    first.map_or(Ok(()), Err)
}

/// Empty the download folder (a download left by an install that was cut short, too).
pub fn clean_work(work: &Path) {
    if let Ok(entries) = std::fs::read_dir(work) {
        for entry in entries.flatten() {
            let path = entry.path();
            let removed = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
            if let Err(e) = removed {
                log::warn!("cannot delete the download {} ({e})", path.display());
            }
        }
    }
}

/// A program run without a console window; its output is returned (stdout + stderr), or the
/// output with the exit code as the error. Gives up after `timeout`.
async fn run(mut command: Command, timeout: Duration) -> Result<String, Problem> {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let program = command.get_program().to_string_lossy().into_owned();
    let mut command = tokio::process::Command::from(command);
    command.kill_on_drop(true);
    let child = command.spawn().map_err(|e| Problem::new("process.start").arg("program", &program).because(e))?;
    let output = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| Problem::new("process.timeout").arg("program", &program).arg("minutes", timeout.as_secs() / 60))?
        .map_err(|e| Problem::new("process.failed").arg("program", &program).because(e))?;
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    let text = text.trim().to_string();
    if output.status.success() {
        Ok(text)
    } else {
        let output = format!("{}: {}", output.status, last_lines(&text, 5));
        Err(Problem::new("process.exit").arg("program", &program).because(output))
    }
}

/// Windows refuses to delete or move a program that is running.
fn in_use(error: &std::io::Error) -> bool {
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    cfg!(windows) && matches!(error.raw_os_error(), Some(ACCESS_DENIED | SHARING_VIOLATION))
}

/// An ARM processor, also under an x64 build (as the official installers check: Windows'
/// PROCESSOR_ARCHITECTURE, macOS' Rosetta flag sysctl.proc_translated).
fn on_arm() -> bool {
    if std::env::consts::ARCH == "aarch64" {
        return true;
    }
    if cfg!(windows) {
        return std::env::var("PROCESSOR_ARCHITECTURE").is_ok_and(|a| a.eq_ignore_ascii_case("ARM64"));
    }
    cfg!(target_os = "macos")
        && Command::new("sysctl")
            .args(["-n", "sysctl.proc_translated"])
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "1")
}

/// The end of a program's output, for an error message.
fn last_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines[lines.len().saturating_sub(count)..].join(" / ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_keep_the_end_of_the_output() {
        assert_eq!(last_lines("a\n\nb\n c \nd\n", 2), "c / d");
        assert_eq!(last_lines("", 3), "");
    }

    #[test]
    fn removing_tries_everything_and_skips_what_is_gone() {
        let dir = std::env::temp_dir().join(format!("tta-clients-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub").join("f"), "x").unwrap();
        std::fs::write(dir.join("file"), "x").unwrap();
        remove_all(&[dir.join("sub"), dir.join("missing"), dir.join("file")]).unwrap();
        assert!(!dir.join("sub").exists() && !dir.join("file").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Windows deletes no file that another program has open (macOS does).
    #[cfg(windows)]
    #[test]
    fn data_in_use_is_deleted_once_it_is_let_go() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("tta-clients-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let hold = |name: &str| std::fs::OpenOptions::new().write(true).create(true).truncate(true).share_mode(0).open(dir.join(name)).unwrap();
        let file = hold("db");
        // Never let go: the failure is told after the wait.
        assert!(remove_data(std::slice::from_ref(&dir), Duration::ZERO).is_err());
        let holder = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(700));
            drop(file);
        });
        remove_data(std::slice::from_ref(&dir), Duration::from_secs(10)).unwrap();
        assert!(!dir.exists());
        holder.join().unwrap();
    }
}
