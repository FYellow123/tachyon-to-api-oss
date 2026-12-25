//! The C functions between an app and the knowledge library. They only carry JSON (protocol.rs):
//! a pointer and a length, good for the length of the call. Neither side frees or keeps the
//! other's memory, and no panic crosses.

use std::ffi::c_void;

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::problem::Problem;

/// Changed whenever the functions or the messages are: an app only takes the library it was
/// built with.
pub const ABI: u32 = 1;

/// Hands an answer to whoever asked: copied before it returns.
pub type Give = unsafe extern "C" fn(to: *mut c_void, data: *const u8, len: usize);

/// The app's functions, called from the library's own threads.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HostTable {
    /// Passed back to each of them.
    pub context: *mut c_void,
    /// An `Event`.
    pub event: unsafe extern "C" fn(context: *mut c_void, data: *const u8, len: usize),
    /// An `Ask`; the `Answer` is given before this returns.
    pub ask: unsafe extern "C" fn(context: *mut c_void, data: *const u8, len: usize, give: Give, to: *mut c_void),
    /// The `Answer` to the command `id`.
    pub done: unsafe extern "C" fn(context: *mut c_void, id: u64, data: *const u8, len: usize),
}

// SAFETY: the functions may be called from any thread, and `context` is only handed back to them
// (remote.rs makes both).
unsafe impl Send for HostTable {}
// SAFETY: as above.
unsafe impl Sync for HostTable {}

pub type Answer = Result<serde_json::Value, Problem>;

pub type AbiFn = unsafe extern "C" fn() -> u32;
/// A `Setup`; false: it could not start.
pub type StartFn = unsafe extern "C" fn(data: *const u8, len: usize, host: HostTable) -> bool;
/// A `Tell`.
pub type TellFn = unsafe extern "C" fn(data: *const u8, len: usize);
/// A `Command`, answered through `HostTable::done` with its `id`.
pub type CommandFn = unsafe extern "C" fn(id: u64, data: *const u8, len: usize);
/// Nobody waits for the command `id` any more.
pub type CancelFn = unsafe extern "C" fn(id: u64);
pub type StopFn = unsafe extern "C" fn();

pub fn to_json(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("a message serializes")
}

/// # Safety
///
/// `data` points to `len` bytes that stay as they are during the call.
pub unsafe fn from_json<T: DeserializeOwned>(data: *const u8, len: usize) -> Result<T, Problem> {
    // SAFETY: the caller's promise.
    let bytes = unsafe { std::slice::from_raw_parts(data, len) };
    serde_json::from_slice(bytes).map_err(Problem::error)
}

/// A `Give` that keeps the answer in the `Vec<u8>` at `to`.
///
/// # Safety
///
/// `to` points to a `Vec<u8>` nobody else uses meanwhile, `data` to `len` bytes.
pub unsafe extern "C" fn keep(to: *mut c_void, data: *const u8, len: usize) {
    // SAFETY: the caller's promise.
    let (kept, bytes) = unsafe { (&mut *to.cast::<Vec<u8>>(), std::slice::from_raw_parts(data, len)) };
    kept.clear();
    kept.extend_from_slice(bytes);
}
