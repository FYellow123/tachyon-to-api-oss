//! Starting a client right after the app installed it (the user's choice, 2026-11-12): Claude
//! Code or Codex in a new terminal window, in the user's home folder; a desktop app's window.
//!
//! Windows: the client is opened the way a double click opens it (ShellExecute), by a copy of
//! this program that ends at once (`--launch`, launch_main). Two reasons, both met the hard way:
//! - ShellExecute hands the new program none of this app's handles. A terminal started by
//!   `cmd /c start` from a process whose input and output are the null device runs its programs
//!   on that null device: an empty window that takes no keys.
//! - With the launcher gone, the client is not in the app's process tree (ending the app in the
//!   Task Manager ends its tree).

use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;
use std::process::{Command, Stdio};

use super::{codex, detect, Kind, Places};
use crate::routing::Client;

/// The launcher: `--launch <program> <parameters> <folder>`; the app hands it the PATH to pass on.
#[cfg(windows)]
pub const LAUNCH_ARG: &str = "--launch";

/// Start `client` as the app installed it (`kind`). Returns what was started, for the log.
pub fn launch(client: Client, kind: Kind, places: &Places) -> Result<String, String> {
    match client {
        Client::Codex if kind == Kind::Desktop && cfg!(windows) => {
            // An app from the Store has no program to start: Windows' shell knows it by its name.
            let opened = Opened { name: "Codex", program: codex::SHELL_APP.into(), parameters: String::new(), folder: plain(&places.home)?, path: String::new() };
            through_launcher(&opened)?;
            Ok(opened.program)
        }
        Client::Codex if kind == Kind::Desktop => {
            let installed = detect(client, places).into_iter().find(|i| i.kind == Kind::Desktop);
            let Some(installed) = installed else { return Err("the desktop app is not found".into()) };
            let opened = desktop_app("Codex", &["Codex.exe"], Path::new(&installed.path))?;
            through_launcher(&opened)?;
            Ok(opened.program)
        }
        Client::ClaudeCode | Client::Codex => {
            let launcher = if client == Client::Codex { places.codex_command() } else { places.claude_launcher() };
            if !launcher.exists() {
                return Err(format!("{} is not there", launcher.display()));
            }
            let opened = terminal(&places.home, &launcher)?;
            through_launcher(&opened)?;
            Ok(format!("{} in {}", launcher.display(), opened.name))
        }
        Client::Opencode => {
            let installed = detect(client, places).into_iter().find(|i| i.kind == Kind::Desktop);
            let Some(installed) = installed else { return Err("the desktop app is not found".into()) };
            let opened = desktop_app("OpenCode", &OPENCODE_PROGRAMS, Path::new(&installed.path))?;
            through_launcher(&opened)?;
            Ok(opened.program)
        }
    }
}

/// What to open, as ShellExecute (Windows) or `open` (macOS) takes it.
#[derive(Debug, PartialEq)]
struct Opened {
    /// For the log: "a PowerShell window", "Terminal", the app.
    name: &'static str,
    program: String,
    parameters: String,
    /// The folder it starts in.
    folder: String,
    /// A folder the new program finds on its PATH (the app has the PATH it started with;
    /// `~/.local/bin` was put on the user's PATH by the install just now).
    path: String,
}

/// A new terminal window in `home` that runs `launcher`. PowerShell stays open when the client
/// ends, so that typing its name starts it again; it runs without the user's profile.
///
/// Windows shows it in the user's default terminal (Windows Terminal, on Windows 11). Not through
/// `wt.exe`: with "run as administrator" on in its settings, Windows Terminal (1.25) hands the
/// command to an elevated window of its own as `-- "<command>"` without escaping the quotes in
/// it, and takes a command with arguments for the name of a program (0x80070002).
fn terminal(home: &Path, launcher: &Path) -> Result<Opened, String> {
    if cfg!(target_os = "macos") {
        // Terminal opens a new window that runs the program, in the home folder.
        return Ok(Opened { name: "Terminal", program: "Terminal".into(), parameters: plain(launcher)?, folder: plain(home)?, path: String::new() });
    }
    // -NoProfile: the user's profile runs before the command and may do anything (one starts
    // PowerShell 7 there: the window sat in that, and the command never ran).
    // In PowerShell's single quotes only the quote itself is special.
    let shell = format!("-NoProfile -NoLogo -NoExit -Command \"& '{}'\"", plain(launcher)?.replace('\'', "''"));
    let path = launcher.parent().map(plain).transpose()?.unwrap_or_default();
    Ok(Opened { name: "a PowerShell window", program: "powershell.exe".into(), parameters: shell, folder: plain(home)?, path })
}

/// The OpenCode desktop app's program on Windows: its name since 2.6, and the one before.
const OPENCODE_PROGRAMS: [&str; 2] = ["opencode-desktop.exe", "OpenCode.exe"];

/// `installed`: the desktop app's folder (Windows, with one of `programs` in it) or its bundle
/// (macOS).
fn desktop_app(name: &'static str, programs: &[&str], installed: &Path) -> Result<Opened, String> {
    let program = match cfg!(windows) {
        true => programs.iter().map(|program| installed.join(program)).find(|program| program.exists()),
        false => Some(installed.to_path_buf()).filter(|bundle| bundle.exists()),
    };
    let program = program.ok_or_else(|| match cfg!(windows) {
        true => format!("{} has no {}", installed.display(), programs.join(" or ")),
        false => format!("{} is not there", installed.display()),
    })?;
    Ok(Opened { name, program: plain(&program)?, parameters: String::new(), folder: plain(installed)?, path: String::new() })
}

/// A path that goes into a command line inside double quotes.
fn plain(path: &Path) -> Result<String, String> {
    let text = path.display().to_string();
    match text.contains(['"', '\r', '\n']) {
        true => Err(format!("{text} cannot be put on a command line")),
        false => Ok(text),
    }
}

/// Windows: run the launcher (this program with `--launch`) and wait for it; it ends as soon
/// as the client is opened.
#[cfg(windows)]
fn through_launcher(opened: &Opened) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot find the app's own program ({e})"))?;
    let mut command = launcher_command(&exe, opened);
    let mut launcher = app_desktop::process::detached_spawn(&mut command).map_err(|e| format!("cannot start the launcher ({e})"))?;
    match launcher.wait() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("cannot open {} (the launcher ended with {status})", opened.program)),
        Err(e) => Err(format!("cannot open {} ({e})", opened.program)),
    }
}

/// macOS: `open` hands the program to the system, which starts it on its own.
#[cfg(target_os = "macos")]
fn through_launcher(opened: &Opened) -> Result<(), String> {
    let mut command = Command::new("open");
    if opened.name == "Terminal" {
        command.args(["-a", &opened.program, &opened.parameters]);
    } else {
        command.arg(&opened.program);
    }
    match command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("open ended with {status}")),
        Err(e) => Err(format!("cannot run open ({e})")),
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn through_launcher(_opened: &Opened) -> Result<(), String> {
    Err("not on this system".into())
}

/// The launcher (`exe --launch …`) for `opened`, with the PATH the program is to find things on:
/// ShellExecute gives the new program the launcher's environment.
#[cfg(windows)]
fn launcher_command(exe: &Path, opened: &Opened) -> Command {
    let mut command = Command::new(exe);
    command.arg(LAUNCH_ARG).args([&opened.program, &opened.parameters, &opened.folder]);
    if !opened.path.is_empty() {
        command.env("PATH", path_with(Path::new(&opened.path)));
    }
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command
}

/// The launcher's main: opens the program and ends (exit code 1: it could not be opened).
#[cfg(windows)]
pub fn launch_main(args: &[String]) {
    let [program, parameters, folder] = args else {
        eprintln!("usage: {LAUNCH_ARG} <program> <parameters> <folder>");
        std::process::exit(2);
    };
    if let Err(code) = shell_open(program, parameters, folder) {
        eprintln!("cannot open {program}: ShellExecute answered {code}");
        std::process::exit(1);
    }
}

/// Open `program` as the shell does (a double click, Win+R): a console program gets a console
/// window of its own, and none of this process's handles. Err: ShellExecute's error code.
#[cfg(windows)]
fn shell_open(program: &str, parameters: &str, folder: &str) -> Result<(), isize> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() };
    let (verb, program, parameters, folder) = (wide("open"), wide(program), wide(parameters), wide(folder));
    // SAFETY: the strings end with a zero and outlive the call.
    let answer = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), program.as_ptr(), parameters.as_ptr(), folder.as_ptr(), SW_SHOWNORMAL) };
    // "Greater than 32" is success; the rest are error codes.
    match answer as isize {
        code if code > 32 => Ok(()),
        code => Err(code),
    }
}

/// This process's PATH with `folder` added, unless it is there.
#[cfg(windows)]
fn path_with(folder: &Path) -> std::ffi::OsString {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let key = |path: &Path| path.to_string_lossy().trim_end_matches('\\').to_lowercase();
    if std::env::split_paths(&current).any(|entry| key(&entry) == key(folder)) {
        return current;
    }
    let mut entries: Vec<PathBuf> = std::env::split_paths(&current).collect();
    entries.push(folder.to_path_buf());
    std::env::join_paths(entries).unwrap_or(current)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn what_opens_claude_code_in_a_terminal() {
        let home = Path::new(r"C:\Users\John Smith");
        let launcher = home.join(".local").join("bin").join("claude.exe");
        let run = r#"-NoProfile -NoLogo -NoExit -Command "& 'C:\Users\John Smith\.local\bin\claude.exe'""#;
        let opened = terminal(home, &launcher).unwrap();
        assert_eq!((opened.folder.as_str(), opened.path.as_str()), (r"C:\Users\John Smith", r"C:\Users\John Smith\.local\bin"));
        assert_eq!((opened.program.as_str(), opened.parameters.as_str()), ("powershell.exe", run));
        // PowerShell's own quote is doubled.
        let quote = Path::new(r"C:\Users\O'Brien\.local\bin\claude.exe");
        assert!(terminal(home, quote).unwrap().parameters.ends_with(r#""& 'C:\Users\O''Brien\.local\bin\claude.exe'""#));
    }

    #[test]
    fn the_launchers_folder_is_added_to_path_once() {
        let folder = Path::new(r"C:\tta-no-such-folder\bin");
        assert!(std::env::split_paths(&path_with(folder)).any(|entry| entry == folder));
        let first = std::env::split_paths(&std::env::var_os("PATH").unwrap()).next().unwrap();
        assert_eq!(path_with(&first), std::env::var_os("PATH").unwrap());
    }

    #[cfg(windows)]
    #[test]
    fn opencodes_program_by_its_new_name_or_the_old_one() {
        let folder = std::env::temp_dir().join(format!("tta-launch-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&folder).unwrap();
        let missing = desktop_app("OpenCode", &OPENCODE_PROGRAMS, &folder).unwrap_err();
        assert!(missing.ends_with("has no opencode-desktop.exe or OpenCode.exe"), "{missing}");
        for program in ["OpenCode.exe", "opencode-desktop.exe"] {
            std::fs::write(folder.join(program), "").unwrap();
            let opened = desktop_app("OpenCode", &OPENCODE_PROGRAMS, &folder).unwrap();
            assert_eq!(opened.program, folder.join(program).display().to_string());
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_launcher_hands_on_the_path() {
        let home = Path::new(r"C:\Users\John Smith");
        let launcher = home.join(".local").join("bin").join("claude.exe");
        let opened = terminal(home, &launcher).unwrap();
        let command = launcher_command(Path::new(r"C:\app\tachyon-to-api.exe"), &opened);
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, [LAUNCH_ARG, opened.program.as_str(), opened.parameters.as_str(), opened.folder.as_str()]);
        let path = command.get_envs().find(|(name, _)| *name == "PATH").and_then(|(_, value)| value).expect("PATH");
        assert!(std::env::split_paths(path).any(|entry| entry == home.join(".local").join("bin")));
        // Nothing to add: the launcher keeps the app's PATH.
        let plain = Opened { path: String::new(), ..opened };
        assert!(launcher_command(Path::new("x.exe"), &plain).get_envs().next().is_none());
    }

    /// Opens a real window (PATH as the test has it; the_launcher_hands_on_the_path covers the
    /// rest): run by hand, `cargo test launch_for_real -- --ignored --nocapture`,
    /// with TTA_LAUNCH_HOME (a folder, best with a space in its name) and TTA_LAUNCH_PROGRAM (a
    /// console program that stays open, standing in for claude.exe). Then look at the window (see pitfalls.md).
    #[test]
    #[ignore]
    fn launch_for_real() {
        let home = PathBuf::from(std::env::var_os("TTA_LAUNCH_HOME").expect("TTA_LAUNCH_HOME"));
        let program = PathBuf::from(std::env::var_os("TTA_LAUNCH_PROGRAM").expect("TTA_LAUNCH_PROGRAM"));
        let opened = terminal(&home, &program).unwrap();
        println!("{opened:?}");
        shell_open(&opened.program, &opened.parameters, &opened.folder).unwrap();
    }
}
