//! The app's side of the knowledge library: loading the DLL and talking to it (abi.rs).

use std::collections::HashMap;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::de::DeserializeOwned;
use tokio::sync::oneshot;

use super::abi::{self, from_json, to_json, Answer, Give, HostTable, ABI};
use super::protocol::{Command, Host, Setup, Tell};
use crate::problem::Problem;

/// The library's file name without what each system puts around it.
const NAME: &str = "knowledge_library";

/// Where the library of the app's `version` is. Windows: beside the program, with the version in its
/// name: both apps are installed into one folder and share the file while they are of one version;
/// when only one was updated, each still finds its own. On a Mac each app has it in its bundle. A
/// build that was not installed (cargo) has it without a version.
pub fn library_path(version: &str) -> Option<PathBuf> {
    let folder = std::env::current_exe().ok()?.parent()?.to_path_buf();
    Some(library_in(&folder, version))
}

fn library_in(folder: &Path, version: &str) -> PathBuf {
    let plain = libloading::library_filename(NAME);
    let installed = match cfg!(target_os = "macos") {
        true => folder.join("../Frameworks").join(&plain),
        false => folder.join(libloading::library_filename(format!("{NAME}-{version}"))),
    };
    if installed.exists() { installed } else { folder.join(plain) }
}

/// What the library's callbacks work with; it stays for the life of the process.
struct Context {
    host: Arc<dyn Host>,
    waiting: Mutex<HashMap<u64, oneshot::Sender<Answer>>>,
}

impl Context {
    fn waiting(&self) -> MutexGuard<'_, HashMap<u64, oneshot::Sender<Answer>>> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The library, loaded and started.
pub struct Remote {
    context: &'static Context,
    next: AtomicU64,
    tell: abi::TellFn,
    command: abi::CommandFn,
    cancel: abi::CancelFn,
    stop: abi::StopFn,
}

impl Remote {
    /// Load the library at `path` and start it. Once in a process: it is never unloaded.
    pub fn start(path: &Path, setup: &Setup, host: Arc<dyn Host>) -> Result<Self, Problem> {
        let failed = |why: String| Problem::new("knowledge.library").arg("path", path.display()).because(why);
        // SAFETY: the library is the app's own, built and installed with it; loading it runs no
        // code of its own but Rust's runtime setup.
        let library = unsafe { libloading::Library::new(path) }.map_err(|e| failed(e.to_string()))?;
        // SAFETY: the types are those the library exports the functions with (crates/knowledge,
        // ffi.rs); the version is checked before any other one is called.
        let (version, start, tell, command, cancel, stop) = unsafe {
            let get = |e: libloading::Error| failed(e.to_string());
            (
                *library.get::<abi::AbiFn>(b"knowledge_library_abi\0").map_err(get)?,
                *library.get::<abi::StartFn>(b"knowledge_library_start\0").map_err(get)?,
                *library.get::<abi::TellFn>(b"knowledge_library_tell\0").map_err(get)?,
                *library.get::<abi::CommandFn>(b"knowledge_library_command\0").map_err(get)?,
                *library.get::<abi::CancelFn>(b"knowledge_library_cancel\0").map_err(get)?,
                *library.get::<abi::StopFn>(b"knowledge_library_stop\0").map_err(get)?,
            )
        };
        // Its threads run until the process ends.
        std::mem::forget(library);
        // SAFETY: it takes nothing and only returns a number.
        let version = unsafe { version() };
        if version != ABI {
            return Err(failed(format!("it speaks version {version}, the app {ABI}")));
        }
        let context: &'static Context = Box::leak(Box::new(Context { host, waiting: Mutex::default() }));
        let table = HostTable { context: std::ptr::from_ref(context).cast_mut().cast(), event, ask, done };
        let setup = to_json(setup);
        // SAFETY: `setup` lives through the call; `context` stays for good and is shared only.
        if !unsafe { start(setup.as_ptr(), setup.len(), table) } {
            return Err(failed("it did not start".into()));
        }
        Ok(Self { context, next: AtomicU64::new(1), tell, command, cancel, stop })
    }

    /// Done when this returns.
    pub fn tell(&self, tell: &Tell) {
        let tell = to_json(tell);
        // SAFETY: `tell` lives through the call.
        unsafe { (self.tell)(tell.as_ptr(), tell.len()) }
    }

    /// The answer to `command`; dropped before that, the command is given up.
    pub async fn command<T: DeserializeOwned>(&self, command: &Command) -> Result<T, Problem> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (sender, answer) = oneshot::channel();
        self.context.waiting().insert(id, sender);
        let _waiting = Waiting { remote: self, id };
        {
            let command = to_json(command);
            // SAFETY: `command` lives through the call.
            unsafe { (self.command)(id, command.as_ptr(), command.len()) }
        }
        let answer = answer.await.map_err(|_| Problem::new("app.quitting"))??;
        serde_json::from_value(answer).map_err(Problem::error)
    }

    /// End it; no command is answered any more.
    pub fn stop(&self) {
        // SAFETY: it takes nothing; after it, the other functions do nothing.
        unsafe { (self.stop)() }
        self.context.waiting().clear();
    }
}

/// Gives a command up when dropped unanswered.
struct Waiting<'a> {
    remote: &'a Remote,
    id: u64,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if self.remote.context.waiting().remove(&self.id).is_some() {
            // SAFETY: it only takes a number.
            unsafe { (self.remote.cancel)(self.id) }
        }
    }
}

/// # Safety
///
/// `context` is the one `Remote::start` made.
unsafe fn context<'a>(context: *mut c_void) -> &'a Context {
    // SAFETY: the caller's promise; it was leaked, and is only ever shared.
    unsafe { &*context.cast::<Context>() }
}

unsafe extern "C" fn event(to: *mut c_void, data: *const u8, len: usize) {
    // SAFETY: the library passes back the context, with `len` bytes at `data`.
    let (to, event) = unsafe { (context(to), from_json(data, len)) };
    match event {
        Ok(event) => {
            let _ = catch_unwind(AssertUnwindSafe(|| to.host.event(event)));
        }
        Err(e) => log::error!("an event of the knowledge library was not understood: {e}"),
    }
}

unsafe extern "C" fn ask(to: *mut c_void, data: *const u8, len: usize, give: Give, asker: *mut c_void) {
    // SAFETY: as for `event`.
    let (to, ask) = unsafe { (context(to), from_json(data, len)) };
    let answer: Answer = ask.and_then(|ask| {
        catch_unwind(AssertUnwindSafe(|| to.host.ask(ask))).unwrap_or_else(|_| Err(Problem::error("the app failed to answer")))
    });
    let answer = to_json(&answer);
    // SAFETY: `give` and `asker` are the library's, good until this returns; `answer` lives on.
    unsafe { give(asker, answer.as_ptr(), answer.len()) }
}

unsafe extern "C" fn done(to: *mut c_void, id: u64, data: *const u8, len: usize) {
    // SAFETY: as for `event`.
    let (to, answer) = unsafe { (context(to), from_json::<Answer>(data, len)) };
    let sender = to.waiting().remove(&id);
    if let Some(sender) = sender {
        let _ = sender.send(answer.and_then(|answer| answer));
    }
}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn each_version_finds_its_own_library() {
        let dir = crate::testing::temp_dir("library");
        let name = |version: &str| dir.join(libloading::library_filename(format!("{NAME}-{version}")));
        for version in ["1.5.0", "1.6.0"] {
            std::fs::write(name(version), "").unwrap();
        }
        assert_eq!(library_in(&dir, "1.5.0"), name("1.5.0"));
        assert_eq!(library_in(&dir, "1.6.0"), name("1.6.0"));
        assert_eq!(library_in(&dir, "1.7.0"), dir.join(libloading::library_filename(NAME)));
        let _ = std::fs::remove_dir_all(dir);
    }
}
