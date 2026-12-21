//! Windows 11 puts a new tray icon in the overflow flyout ("^"). The first time this exe's icon
//! shows up, it is marked as shown next to the clock (`IsPromoted` = 1 in its entry under
//! `HKCU\Control Panel\NotifyIconSettings`, which Explorer writes when the icon is first added).
//! Once the entry has a value (also 0, when the user hid it in Settings → Personalization →
//! Taskbar) it is left alone. Windows 10 keeps this elsewhere and is not touched.

use std::path::{Path, PathBuf};
use std::time::Duration;

const SETTINGS: &str = r"Control Panel\NotifyIconSettings";
const VALUE: &str = "IsPromoted";
/// Explorer may write the entry a little after the icon is added.
const TRIES: u32 = 20;
const WAIT: Duration = Duration::from_millis(500);

/// Mark this exe's tray icon as shown, unless Windows already has a choice for it (in the background).
pub fn once() {
    let Ok(exe) = std::env::current_exe() else { return };
    std::thread::spawn(move || {
        for _ in 0..TRIES {
            if let Some(promoted) = promote(&exe) {
                if promoted {
                    log::info!("tray: the icon is now shown on the taskbar instead of the overflow");
                }
                return;
            }
            std::thread::sleep(WAIT);
        }
        log::info!("tray: Windows has no notify icon settings entry for this exe; leaving it as it is");
    });
}

/// Some(true): marked as shown now; Some(false): the entry has a choice already; None: no entry yet.
fn promote(exe: &Path) -> Option<bool> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
    use winreg::RegKey;

    let settings = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(SETTINGS, KEY_READ).ok()?;
    let mut found = None;
    for name in settings.enum_keys().flatten() {
        let Ok(entry) = settings.open_subkey_with_flags(&name, KEY_READ | KEY_SET_VALUE) else { continue };
        let Ok(stored) = entry.get_value::<String, _>("ExecutablePath") else { continue };
        if !same_exe(&stored, exe, known_folder) {
            continue;
        }
        if entry.get_value::<u32, _>(VALUE).is_ok() {
            found.get_or_insert(false);
            continue;
        }
        match entry.set_value(VALUE, &1u32) {
            Ok(()) => found = Some(true),
            Err(e) => {
                log::warn!("tray: cannot mark the icon as shown: {e}");
                found.get_or_insert(false);
            }
        }
    }
    found
}

/// Whether Explorer's `ExecutablePath` is `exe`. It writes a path under a known folder as
/// `{folder id}\rest` (Program Files, System32, ...), and long names where the exe may have been
/// started by its short name (`BANGYA~1.YUA`), so existing files are compared as real paths.
fn same_exe(stored: &str, exe: &Path, resolve: impl Fn(&str) -> Option<PathBuf>) -> bool {
    let stored = match stored.strip_prefix('{').and_then(|rest| rest.split_once("}\\")) {
        Some((id, rest)) => match resolve(id) {
            Some(folder) => folder.join(rest),
            None => return false,
        },
        None => PathBuf::from(stored),
    };
    // Other programs' entries are passed over by name, before their paths are looked up (one on
    // a network drive that is offline can take seconds).
    let name = |path: &Path| path.file_name().map(|name| name.to_string_lossy().to_lowercase());
    let real = std::fs::canonicalize(exe);
    if name(&stored) != name(exe) && name(&stored) != real.as_deref().ok().and_then(name) {
        return false;
    }
    match (std::fs::canonicalize(&stored), real) {
        (Ok(stored), Ok(exe)) => stored == exe,
        _ => stored.to_string_lossy().eq_ignore_ascii_case(&exe.to_string_lossy()),
    }
}

/// The folder of a known folder id ("6D809377-6AF0-444B-8957-A3773F02200E").
fn known_folder(id: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::core::GUID;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;

    let hex: String = id.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 {
        return None;
    }
    let guid = GUID::from_u128(u128::from_str_radix(&hex, 16).ok()?);
    let mut path = std::ptr::null_mut();
    // SAFETY: `guid` and `path` outlive the call; the returned string is freed below, also on failure.
    let hr = unsafe { SHGetKnownFolderPath(&guid, 0, std::ptr::null_mut(), &mut path) };
    let folder = (hr >= 0 && !path.is_null()).then(|| {
        // SAFETY: on success `path` is a NUL-terminated wide string, freed only below.
        PathBuf::from(unsafe { std::ffi::OsString::from_wide(windows_core::PWSTR(path).as_wide()) })
    });
    // SAFETY: allocated by SHGetKnownFolderPath (null is allowed).
    unsafe { CoTaskMemFree(path as _) };
    folder
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Option<PathBuf> {
        None
    }

    #[test]
    fn a_full_path_is_compared_ignoring_case() {
        let exe = Path::new(r"C:\Users\me\AppData\Local\Tachyon to API\tachyon-to-api.exe");
        assert!(same_exe(r"c:\users\ME\AppData\Local\Tachyon to API\TACHYON-TO-API.exe", exe, none));
        assert!(!same_exe(r"C:\Users\me\AppData\Local\Other\tachyon-to-api.exe", exe, none));
    }

    #[test]
    fn an_existing_file_is_compared_as_its_real_path() {
        let dir = std::env::temp_dir().join(format!("tta-promote-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Tachyon-To-API.exe");
        std::fs::write(&exe, b"").unwrap();
        // The real (long) path, as Explorer writes it, against the path the exe was started by.
        let real = std::fs::canonicalize(&exe).unwrap();
        let real = real.to_string_lossy();
        assert!(same_exe(real.strip_prefix(r"\\?\").unwrap_or(&real), &exe, none));
        assert!(same_exe(&dir.join("TACHYON-TO-API.EXE").to_string_lossy(), &exe, none));
        assert!(!same_exe(&dir.join("sub").join("Tachyon-To-API.exe").to_string_lossy(), &exe, none));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_known_folder_id_is_resolved() {
        let exe = Path::new(r"C:\Program Files\Tachyon to API\tachyon-to-api.exe");
        let program_files = |id: &str| {
            (id == "6D809377-6AF0-444B-8957-A3773F02200E").then(|| PathBuf::from(r"C:\Program Files"))
        };
        assert!(same_exe(r"{6D809377-6AF0-444B-8957-A3773F02200E}\Tachyon to API\tachyon-to-api.exe", exe, program_files));
        assert!(!same_exe(r"{F38BF404-1D43-42F2-9305-67DE0B28FC23}\Tachyon to API\tachyon-to-api.exe", exe, program_files));
    }

    #[test]
    fn the_program_files_id_is_known() {
        let folder = known_folder("6D809377-6AF0-444B-8957-A3773F02200E").expect("Program Files");
        assert!(folder.join("x").is_absolute());
        assert!(known_folder("not a guid").is_none());
    }
}
