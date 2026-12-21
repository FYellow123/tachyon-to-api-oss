//! Apply, restore and refresh the clients' config files. A state file remembers how to undo
//! each change, so a run that was killed can still be undone.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::claude::{claude_config_dir, claude_settings_in};
use super::entry::{prepare, restore_logged, Entry};
use super::files::write;
use super::opencode::{opencode_config_dir, opencode_config_in};
use super::opencode_service::{env_of, service_config_in, Env, Given};
use super::{sessions, Client, Force, Target};
use crate::problem::Problem;

/// Routes the clients' config files in the given directories; one per app.
pub struct Router {
    state_file: PathBuf,
    claude_dir: PathBuf,
    opencode_dir: PathBuf,
    lock: Mutex<()>,
    /// OpenCode's service.json is kept up to date (see follow_opencode_service).
    following: AtomicBool,
}

/// The files the router changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum File {
    Config(Client),
    /// OpenCode's service.json (opencode_service.rs).
    OpencodeService,
}

impl File {
    const ALL: [File; 3] = [File::Config(Client::ClaudeCode), File::Config(Client::Opencode), File::OpencodeService];

    fn client(self) -> Client {
        match self {
            File::Config(client) => client,
            File::OpencodeService => Client::Opencode,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    claude: Option<Entry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    opencode: Option<Entry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    opencode_service: Option<Entry>,
}

impl State {
    fn slot(&mut self, file: File) -> &mut Option<Entry> {
        match file {
            File::Config(Client::ClaudeCode) => &mut self.claude,
            File::Config(Client::Opencode) => &mut self.opencode,
            File::OpencodeService => &mut self.opencode_service,
        }
    }

    fn is_empty(&self) -> bool {
        self.claude.is_none() && self.opencode.is_none() && self.opencode_service.is_none()
    }
}

impl Router {
    pub fn new(state_file: PathBuf, claude_dir: PathBuf, opencode_dir: PathBuf) -> Self {
        Self { state_file, claude_dir, opencode_dir, lock: Mutex::new(()), following: AtomicBool::new(false) }
    }

    /// The user's real config directories (None if the home directory is unknown).
    pub fn for_user(state_file: PathBuf) -> Option<Self> {
        Some(Self::new(state_file, claude_config_dir()?, opencode_config_dir()?))
    }

    /// The file routing `client` would change now.
    pub fn config_path(&self, client: Client) -> PathBuf {
        match client {
            Client::ClaudeCode => claude_settings_in(&self.claude_dir),
            Client::Opencode => opencode_config_in(&self.opencode_dir),
        }
    }

    /// Route one client (the other is left as it is); returns the file changed.
    ///
    /// A client already in the state file (e.g. left over from a run that was killed) is
    /// restored first, so the state always records the user's own values.
    pub fn apply(&self, client: Client, target: &Target) -> Result<PathBuf, Problem> {
        let _guard = self.guard();
        let mut state = self.load_state()?;
        let file = File::Config(client);
        if let Some(entry) = state.slot(file).take()
            && let Err(e) = restore_logged(client, &entry)
        {
            // What the file held before routing is only in the state file, which stays as it is.
            log::warn!("not routing {}: its config could not be restored first", client.name());
            return Err(Problem::new("routing.restore_first").arg("path", entry.path.display()).within(e));
        }
        let path = self.config_path(client);
        let entry = match prepare(client, &path, target, false) {
            Ok(entry) => entry,
            Err(e) => {
                log::warn!("not routing {}: {e}", client.name());
                self.save_state(&state)?;
                return Err(e);
            }
        };
        if let Err(e) = self.set(&mut state, file, entry) {
            log::warn!("not routing {}: {e}", client.name());
            return Err(e);
        }
        log::info!("routing enabled for {}", client.name());
        Ok(path)
    }

    /// Claude Code is not routed but has the app's MCP server: its requests to this PC are kept
    /// out of a proxy (claude::local_keys, which routing sets too) until restore, or until it
    /// is routed. True when its settings.json changed.
    pub fn apply_local(&self, target: &Target) -> Result<bool, Problem> {
        let _guard = self.guard();
        let mut state = self.load_state()?;
        if state.claude.as_ref().is_some_and(|entry| !entry.local) {
            return Ok(false); // routed: it has them
        }
        self.follow(&mut state, File::Config(Client::ClaudeCode), self.config_path(Client::ClaudeCode), target)
    }

    /// Set the keys of a `local` entry, or bring them up to date (another address of the app,
    /// another proxy); true when the file changed.
    fn follow(&self, state: &mut State, file: File, path: PathBuf, target: &Target) -> Result<bool, Problem> {
        match state.slot(file) {
            Some(entry) => {
                let before = entry.clone();
                if !entry.refresh(file.client(), target, Force::NONE) {
                    return Ok(false);
                }
                self.commit(state, file, Some(before))?;
            }
            None => {
                let entry = prepare(file.client(), &path, target, true)?;
                if entry.changes_nothing() {
                    return Ok(false);
                }
                self.set(state, file, entry)?;
            }
        }
        Ok(true)
    }

    /// OpenCode is routed, or has the app's MCP server: the settings of its background service
    /// name the proxy the system finds (opencode_service.rs), until restore. True when they
    /// changed; a service that runs already has to be started anew then, see
    /// opencode_service_outdated.
    pub fn follow_opencode_service(&self, target: &Target) -> Result<bool, Problem> {
        let _guard = self.guard();
        let mut state = self.load_state()?;
        let changed = self.follow(&mut state, File::OpencodeService, service_config_in(&self.opencode_dir), target)?;
        self.note_given(state.opencode_service.as_ref().map(env_of).unwrap_or_default());
        self.following.store(true, Ordering::SeqCst);
        Ok(changed)
    }

    /// Undo follow_opencode_service. A service that runs keeps what it has.
    pub fn restore_opencode_service(&self) -> Vec<(Client, Problem)> {
        self.restore_files(&[File::OpencodeService])
    }

    /// OpenCode's service that started at `started` (ms since 1970) has another proxy than its
    /// settings say now, while the app keeps them.
    pub fn opencode_service_outdated(&self, started: u64) -> bool {
        self.following.load(Ordering::SeqCst) && {
            let _guard = self.guard();
            Given::load(&self.given_file()).outdated(started)
        }
    }

    /// Where `Given` is kept, next to the state file; it stays when the state file goes.
    fn given_file(&self) -> PathBuf {
        self.state_file.with_file_name("opencode-service-env.json")
    }

    /// service.json says `env` now.
    fn note_given(&self, env: Env) {
        let file = self.given_file();
        let mut given = Given::load(&file);
        if given.change(now(), env)
            && let Err(e) = write(&file, &serde_json::to_string(&given).expect("what was given serializes"))
        {
            log::warn!("cannot note what OpenCode's service is given: {e}");
        }
    }

    /// Undo apply_local (routing's own keys stay).
    pub fn restore_local(&self) -> Vec<(Client, Problem)> {
        let local = self.load_state().is_ok_and(|state| state.claude.is_some_and(|entry| entry.local));
        if local { self.restore(Some(Client::ClaudeCode)) } else { Vec::new() }
    }

    /// Record `entry` in the state file, then write the client's file.
    fn set(&self, state: &mut State, file: File, entry: Entry) -> Result<(), Problem> {
        *state.slot(file) = Some(entry);
        self.commit(state, file, None)
    }

    /// Save the state, then write `file` as its entry says. If the file cannot be
    /// written, the entry is `before` again (None: there was none): the state says what the file
    /// holds.
    fn commit(&self, state: &mut State, file: File, before: Option<Entry>) -> Result<(), Problem> {
        // Persist what to undo before touching the client's file.
        if let Err(e) = self.save_state(state) {
            *state.slot(file) = before; // nothing was written: the entry is what it was
            return Err(e);
        }
        let Some(entry) = state.slot(file).as_ref() else { return Ok(()) };
        if let Err(e) = write(&entry.path, &entry.written) {
            let error = Problem::new("file.write").arg("path", entry.path.display()).because(e);
            *state.slot(file) = before;
            let _ = self.save_state(state);
            return Err(error);
        }
        Ok(())
    }

    /// Undo apply for one client, or everything the router changed (None); safe to call
    /// repeatedly. Returns the clients whose config could not be put back, with the reason.
    pub fn restore(&self, client: Option<Client>) -> Vec<(Client, Problem)> {
        match client {
            Some(client) => self.restore_files(&[File::Config(client)]),
            None => self.restore_files(&File::ALL),
        }
    }

    fn restore_files(&self, files: &[File]) -> Vec<(Client, Problem)> {
        let service = files.contains(&File::OpencodeService);
        if service {
            self.following.store(false, Ordering::SeqCst);
        }
        let _guard = self.guard();
        if !self.state_file.exists() {
            return Vec::new();
        }
        let mut state = match self.load_state() {
            Ok(state) => state,
            Err(e) => {
                log::error!("{e}");
                let mut clients: Vec<Client> = files.iter().map(|file| file.client()).collect();
                clients.dedup(); // OpenCode's two are neighbours
                return clients.into_iter().map(|c| (c, e.clone())).collect();
            }
        };
        let mut failed = Vec::new();
        for &file in files {
            let Some(entry) = state.slot(file).take() else { continue };
            match restore_logged(file.client(), &entry) {
                Ok(()) if file == File::Config(Client::ClaudeCode) && !entry.local => self.note_unrouted(),
                Ok(()) if file == File::OpencodeService => self.note_given(Env::new()),
                Ok(()) => {}
                Err(e) => {
                    // Kept: it is the only record of what the file held, for the next try.
                    *state.slot(file) = Some(entry);
                    failed.push((file.client(), e));
                }
            }
        }
        if let Err(e) = self.save_state(&state) {
            log::error!("{e}");
        }
        failed
    }

    /// Follow a new model list (OpenCode models and default, Claude Code picker rows), address,
    /// key, default model or default effort; returns the clients whose config file changed.
    ///
    /// Claude Code's `model` and `effortLevel` follow the defaults only while they still hold
    /// what we wrote (/model and /effort save a session's pick there), unless `force` says the
    /// user just chose a new default in the app.
    pub fn refresh(&self, target: &Target, force: Force) -> Vec<Client> {
        let _guard = self.guard();
        let mut state = match self.load_state() {
            Ok(state) => state,
            Err(e) => {
                log::error!("{e}");
                return Vec::new();
            }
        };
        let mut changed = Vec::new();
        for client in Client::ALL {
            let file = File::Config(client);
            let Some(entry) = state.slot(file).as_mut() else { continue };
            let before = entry.clone();
            if !entry.refresh(client, target, force) {
                continue;
            }
            match self.commit(&mut state, file, Some(before)) {
                Ok(()) => changed.push(client),
                Err(e) => log::warn!("cannot refresh {} config: {e}", client.name()),
            }
        }
        changed
    }

    /// The clients routed now (per the state file).
    pub fn routed(&self) -> Vec<Client> {
        let _guard = self.guard();
        let mut state = self.load_state().unwrap_or_default();
        Client::ALL.into_iter().filter(|c| state.slot(File::Config(*c)).as_ref().is_some_and(|entry| !entry.local)).collect()
    }

    /// Claude Code's running sessions that routing it now would move over to the proxy (see
    /// sessions.rs): the ones started since its routing last ended. A session from before then
    /// was there while Claude Code was routed, and has the proxy's address already.
    pub fn sessions_in_the_way(&self) -> usize {
        let unrouted = std::fs::read_to_string(self.unrouted_file()).ok().and_then(|text| text.trim().parse().ok());
        sessions::running_since(&self.claude_dir, unrouted)
    }

    /// Where the time Claude Code's routing last ended is kept (ms since 1970), next to the
    /// state file; it stays when the state file goes.
    fn unrouted_file(&self) -> PathBuf {
        self.state_file.with_file_name("claude-unrouted-at")
    }

    /// Claude Code's routing has just ended (see sessions_in_the_way).
    fn note_unrouted(&self) {
        if let Err(e) = write(&self.unrouted_file(), &now().to_string()) {
            log::warn!("cannot note when claude's routing ended: {e}");
        }
    }

    fn guard(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn load_state(&self) -> Result<State, Problem> {
        let text = match std::fs::read_to_string(&self.state_file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(State::default()),
            Err(e) => return Err(Problem::new("file.read").arg("path", self.state_file.display()).because(e)),
        };
        serde_json::from_str(&text).map_err(|e| Problem::new("file.parse").arg("path", self.state_file.display()).because(e))
    }

    fn save_state(&self, state: &State) -> Result<(), Problem> {
        let result = if state.is_empty() {
            match std::fs::remove_file(&self.state_file) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            }
        } else {
            let text = serde_json::to_string_pretty(state).expect("routing state serializes");
            write(&self.state_file, &text)
        };
        result.map_err(|e| Problem::new("file.write").arg("path", self.state_file.display()).because(e))
    }
}

/// ms since 1970.
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}

#[cfg(test)]
mod tests;
