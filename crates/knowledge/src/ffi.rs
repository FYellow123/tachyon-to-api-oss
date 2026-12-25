//! What the DLL exports (app_shared::knowledge::abi says how it is used): one engine in a process,
//! on a runtime of its own.

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use app_shared::knowledge::abi::{self, from_json, to_json, Answer, HostTable, ABI};
use app_shared::knowledge::protocol::{Ask, Command, Event, Host, Setup, Tell};
use futures_util::FutureExt;
use serde_json::Value;
use tokio::task::AbortHandle;

use crate::problem::Problem;
use crate::{About, Engine};

/// How long the work in progress may take to end when the app quits.
const STOP_WITHIN: Duration = Duration::from_secs(2);

struct Running {
    engine: Arc<Engine>,
    host: HostTable,
    /// None once stopped.
    runtime: Mutex<Option<tokio::runtime::Runtime>>,
    /// The commands in progress.
    commands: Mutex<HashMap<u64, AbortHandle>>,
}

static RUNNING: OnceLock<Running> = OnceLock::new();

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The app behind its table.
struct App(HostTable);

impl Host for App {
    fn event(&self, event: Event) {
        let event = to_json(&event);
        // SAFETY: the app's function with its context; `event` lives through the call.
        unsafe { (self.0.event)(self.0.context, event.as_ptr(), event.len()) }
    }

    fn ask(&self, ask: Ask) -> Result<Value, Problem> {
        let ask = to_json(&ask);
        let mut answer: Vec<u8> = Vec::new();
        // SAFETY: as in `event`; `keep` gets the Vec it is made for, which nobody else uses.
        unsafe { (self.0.ask)(self.0.context, ask.as_ptr(), ask.len(), abi::keep, (&raw mut answer).cast()) }
        serde_json::from_slice::<Answer>(&answer).map_err(Problem::error)?
    }
}

/// The library's log goes to the app's.
struct Log(Arc<App>);

impl log::Log for Log {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true // log's own maximum decides (Tell::Trace)
    }

    fn log(&self, record: &log::Record) {
        // Below info, only the library's own lines: the HTTP crates' carry cookies and tokens.
        let own = ["knowledge_library", "app_shared"].iter().any(|name| record.target().starts_with(name));
        if own || record.level() <= log::Level::Info {
            self.0.event(Event::Log { level: record.level().to_string(), target: record.target().into(), text: record.args().to_string() });
        }
    }

    fn flush(&self) {}
}

#[unsafe(no_mangle)]
pub extern "C" fn knowledge_library_abi() -> u32 {
    ABI
}

/// # Safety
///
/// `data` points to `len` bytes; the functions of `host` can be called with its context, from any
/// thread, until the process ends.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn knowledge_library_start(data: *const u8, len: usize, host: HostTable) -> bool {
    // SAFETY: the caller's promise.
    let setup = unsafe { from_json::<Setup>(data, len) };
    let started = catch_unwind(AssertUnwindSafe(|| {
        let app = Arc::new(App(host));
        if log::set_boxed_logger(Box::new(Log(app.clone()))).is_ok() {
            log::set_max_level(log::LevelFilter::Info);
        }
        let setup = setup.inspect_err(|e| log::error!("the knowledge library's setup was not understood: {e}")).ok()?;
        crate::set_about(About { name: setup.name.clone().leak(), version: setup.version.clone().leak() });
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(4).thread_name("knowledge").enable_all().build();
        let runtime = runtime.inspect_err(|e| log::error!("the knowledge library has no threads: {e}")).ok()?;
        let engine = {
            let _within = runtime.enter();
            Engine::new(setup, app)
        };
        RUNNING.set(Running { engine, host, runtime: Mutex::new(Some(runtime)), commands: Mutex::default() }).ok()
    }));
    matches!(started, Ok(Some(())))
}

/// # Safety
///
/// `data` points to `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn knowledge_library_tell(data: *const u8, len: usize) {
    // SAFETY: the caller's promise.
    let tell = unsafe { from_json::<Tell>(data, len) };
    let Some(running) = RUNNING.get() else { return };
    match tell {
        Ok(tell) => {
            let _ = catch_unwind(AssertUnwindSafe(|| running.engine.tell(tell)));
        }
        Err(e) => log::error!("the app's word was not understood: {e}"),
    }
}

/// # Safety
///
/// `data` points to `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn knowledge_library_command(id: u64, data: *const u8, len: usize) {
    // SAFETY: the caller's promise.
    let command = unsafe { from_json::<Command>(data, len) };
    let Some(running) = RUNNING.get() else { return };
    let work = async move {
        let answer: Answer = match command {
            Ok(command) => {
                let work = AssertUnwindSafe(running.engine.command(command)).catch_unwind().await;
                work.unwrap_or_else(|_| Err(Problem::error("the knowledge library failed; its log says why")))
            }
            Err(e) => Err(e),
        };
        if lock(&running.commands).remove(&id).is_none() {
            return; // given up meanwhile
        }
        let answer = to_json(&answer);
        // SAFETY: the app's function with its context; `answer` lives through the call.
        unsafe { (running.host.done)(running.host.context, id, answer.as_ptr(), answer.len()) }
    };
    // The app waits in vain after `knowledge_library_stop`: it is quitting.
    let runtime = lock(&running.runtime);
    if let Some(runtime) = runtime.as_ref() {
        // Held until the handle is in: the task takes it out when it is done.
        let mut commands = lock(&running.commands);
        commands.insert(id, runtime.spawn(work).abort_handle());
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn knowledge_library_cancel(id: u64) {
    let task = RUNNING.get().and_then(|running| lock(&running.commands).remove(&id));
    if let Some(task) = task {
        task.abort();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn knowledge_library_stop() {
    let Some(running) = RUNNING.get() else { return };
    running.engine.tell(Tell::Quit);
    let runtime = lock(&running.runtime).take();
    if let Some(runtime) = runtime {
        runtime.shutdown_timeout(STOP_WITHIN);
    }
}
