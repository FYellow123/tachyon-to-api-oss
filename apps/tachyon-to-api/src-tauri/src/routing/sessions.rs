//! Claude Code's sessions that run now.
//!
//! A running session reads settings.json again when it changes: what routing writes into `env`
//! is in the session's environment seconds later, and stays there when the keys are taken out
//! again. Switching routing on would move a session that talks to Anthropic over to the proxy
//! for good, with the conversation it has (seen with 2.1.336, 2026-12-04). So Claude Code is
//! routed only while no session runs that is not on the proxy already (app/switches.rs).
//!
//! Claude Code keeps a file per running session, `sessions/<pid>.json` in its config folder. A
//! version that keeps none has no sessions as far as this goes: it is routed right away.

use std::path::Path;

use serde_json::Value;

/// The running sessions that started after `since` (ms since 1970; None: all of them).
pub(super) fn running_since(claude_dir: &Path, since: Option<u64>) -> usize {
    let Ok(files) = std::fs::read_dir(claude_dir.join("sessions")) else { return 0 };
    files
        .flatten()
        .map(|file| file.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| started(&path))
        .filter(|started| since.is_none_or(|since| *started > since))
        .count()
}

/// When the session of this file started (ms since 1970), if it still runs. A session that
/// does not say when counts as started just now.
fn started(path: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(path).ok()?;
    let session: Value = serde_json::from_str(&text).ok()?;
    let pid = u32::try_from(session["pid"].as_u64()?).ok()?;
    let said = session["startedAt"].as_u64().unwrap_or(u64::MAX);
    process_started(pid, number(&session["procStart"]), said)
}

/// A number Claude Code may have written as text (one too large for JavaScript's numbers).
fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

/// 1601 to 1970, in the 100 ns of a FILETIME.
#[cfg(windows)]
const FILETIME_1970: u64 = 116_444_736_000_000_000;

/// When the process started (ms since 1970), if it runs and is the session's: Windows gives a
/// pid to another process later, so `created` (the session's `procStart`, the FILETIME its
/// process was created at) has to be this one's. The environment is the process's, so its own
/// start counts, not `said` (the session's, which is later after a /clear, say).
#[cfg(windows)]
fn process_started(pid: u32, created: Option<u64>, said: u64) -> Option<u64> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, FILETIME, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    };
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut creation, mut exit, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: plain Win32 calls on a handle this function owns, with out-pointers to its own
    // variables; a null handle is not used.
    let (running, known) = unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            // There, but not ours to look at (another user's, say): it runs.
            return (GetLastError() == ERROR_ACCESS_DENIED).then_some(said);
        }
        let running = WaitForSingleObject(handle, 0) == WAIT_TIMEOUT;
        let known = GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) != 0;
        CloseHandle(handle);
        (running, known)
    };
    if !running {
        return None;
    }
    if !known {
        return Some(said);
    }
    let ticks = (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
    if created.is_some_and(|created| created != ticks) {
        return None; // the pid is another process's now
    }
    Some(ticks.saturating_sub(FILETIME_1970) / 10_000)
}

/// When the session started (as it says), if its process is there.
#[cfg(unix)]
fn process_started(pid: u32, _created: Option<u64>, said: u64) -> Option<u64> {
    use nix::errno::Errno;
    use nix::sys::signal::kill;
    use nix::unistd::Pid;
    let pid = i32::try_from(pid).ok().filter(|pid| *pid > 0).map(Pid::from_raw)?;
    // No signal: only checks that the process exists (EPERM: it does, as another user's).
    matches!(kill(pid, None), Ok(()) | Err(Errno::EPERM)).then_some(said)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::test_support::*;

    fn session(s: &Scratch, pid: u32, fields: &str) {
        put(&s.dir.join("claude").join("sessions").join(format!("{pid}.json")), &format!("{{\"pid\":{pid}{fields}}}"));
    }

    /// A process that has ended: its pid is free (and not given out again right away).
    fn ended_pid() -> u32 {
        let program = if cfg!(windows) { "cmd" } else { "true" };
        let args: &[&str] = if cfg!(windows) { &["/c", "exit"] } else { &[] };
        let mut child = std::process::Command::new(program).args(args).spawn().unwrap();
        child.wait().unwrap();
        child.id()
    }

    #[test]
    fn no_sessions_folder_means_no_sessions() {
        let s = Scratch::new();
        assert_eq!(running_since(&s.dir.join("claude"), None), 0);
    }

    #[test]
    fn only_sessions_whose_process_runs_count() {
        let s = Scratch::new();
        let dir = s.dir.join("claude");
        session(&s, std::process::id(), ",\"startedAt\":1000");
        session(&s, ended_pid(), ",\"startedAt\":1000");
        put(&dir.join("sessions").join("1.key"), "not a session");
        put(&dir.join("sessions").join("broken.json"), "{");
        assert_eq!(running_since(&dir, None), 1);
    }

    #[test]
    fn sessions_from_before_are_left_out() {
        let s = Scratch::new();
        let dir = s.dir.join("claude");
        // On Windows the process's own start counts (this test's, a moment ago).
        session(&s, std::process::id(), ",\"startedAt\":5000");
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
        assert_eq!(running_since(&dir, Some(if cfg!(windows) { now } else { 5000 })), 0);
        assert_eq!(running_since(&dir, Some(if cfg!(windows) { now - 3_600_000 * 24 * 365 } else { 4999 })), 1);
    }

    #[cfg(windows)]
    #[test]
    fn a_pid_given_to_another_process_is_not_the_session() {
        let s = Scratch::new();
        session(&s, std::process::id(), ",\"startedAt\":1000,\"procStart\":\"123\"");
        assert_eq!(running_since(&s.dir.join("claude"), None), 0);
    }
}
