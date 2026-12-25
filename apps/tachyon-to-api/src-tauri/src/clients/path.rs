//! Putting a command folder on PATH: Claude Code's (~/.local/bin; `claude install` only says how
//! to do it by hand), and Codex's. Windows: the user's PATH (new terminals get it); macOS: a line in the login
//! shell's profile. Left there on uninstall (other tools use the folder too).

use std::path::Path;

/// The line a shell profile gets.
#[cfg_attr(windows, allow(dead_code))]
const PROFILE_LINE: &str = r#"export PATH="$HOME/.local/bin:$PATH""#;
#[cfg_attr(windows, allow(dead_code))]
const PROFILE_COMMENT: &str = "# Added by Tachyon to API: Claude Code's command folder";

/// Put `dir` on the user's PATH unless it is there already; true if it was added.
pub(super) fn ensure(dir: &Path) -> Result<bool, String> {
    #[cfg(windows)]
    return windows::ensure(dir);
    #[cfg(not(windows))]
    {
        let home = std::env::home_dir().ok_or("no home folder")?;
        let shell = std::env::var("SHELL").unwrap_or_default();
        let _ = dir; // always ~/.local/bin: the profile line says $HOME
        add_to_profile(&home.join(profile_name(&shell, |name| home.join(name).exists())))
    }
}

/// The profile a login shell reads. A bash login shell reads only the first of its three that
/// exists: making a .bash_profile would hide the user's own .bash_login or .profile.
#[cfg_attr(windows, allow(dead_code))]
fn profile_name(shell: &str, exists: impl Fn(&str) -> bool) -> &'static str {
    if !shell.ends_with("bash") {
        return ".zprofile";
    }
    [".bash_profile", ".bash_login", ".profile"].into_iter().find(|name| exists(name)).unwrap_or(".bash_profile")
}

/// Append the PATH line to a shell profile that does not mention ~/.local/bin yet.
#[cfg_attr(windows, allow(dead_code))]
fn add_to_profile(profile: &Path) -> Result<bool, String> {
    let text = match std::fs::read_to_string(profile) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("cannot read {} ({e})", profile.display())),
    };
    if text.contains(".local/bin") {
        return Ok(false);
    }
    let separator = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
    let added = format!("{separator}\n{PROFILE_COMMENT}\n{PROFILE_LINE}\n");
    // Appended: what the profile holds is never written again.
    let appended = std::fs::OpenOptions::new().create(true).append(true).open(profile).and_then(|mut file| {
        use std::io::Write;
        file.write_all(added.as_bytes())
    });
    appended.map_err(|e| format!("cannot write {} ({e})", profile.display()))?;
    log::info!("added ~/.local/bin to PATH in {}", profile.display());
    Ok(true)
}

/// The same folder, as PATH entries are compared: no trailing separator, any case.
#[cfg_attr(not(windows), allow(dead_code))]
fn same_dir(a: &str, b: &str) -> bool {
    let trim = |s: &str| s.trim().trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase();
    !a.trim().is_empty() && trim(a) == trim(b)
}

/// `path` (a PATH value) with `dir` appended.
#[cfg_attr(not(windows), allow(dead_code))]
fn appended(path: &str, dir: &str) -> String {
    let path = path.trim_end_matches(';');
    if path.is_empty() { dir.to_string() } else { format!("{path};{dir}") }
}

#[cfg(windows)]
mod windows {
    use std::path::Path;

    use winreg::enums::{RegType, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
    use winreg::{RegKey, RegValue};

    use super::{appended, same_dir};

    pub(super) fn ensure(dir: &Path) -> Result<bool, String> {
        let dir = dir.display().to_string();
        // Saved PATHs (the user's and the machine's), expanded.
        if app_shared::clients::registry::path_dirs().iter().any(|d| same_dir(&d.display().to_string(), &dir)) {
            return Ok(false);
        }
        let key = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags("Environment", KEY_READ | KEY_SET_VALUE)
            .map_err(|e| format!("cannot open the user's environment ({e})"))?;
        // Keep the value's type: REG_EXPAND_SZ PATHs hold %VARIABLES%.
        let (current, vtype) = match key.get_raw_value("Path") {
            Ok(value) if matches!(value.vtype, RegType::REG_SZ | RegType::REG_EXPAND_SZ) => (utf16_text(&value.bytes), value.vtype),
            Ok(_) => return Err("the user's PATH is not text".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (String::new(), RegType::REG_EXPAND_SZ),
            Err(e) => return Err(format!("cannot read the user's PATH ({e})")),
        };
        let value = RegValue { bytes: utf16_bytes(&appended(&current, &dir)).into(), vtype };
        key.set_raw_value("Path", &value).map_err(|e| format!("cannot change the user's PATH ({e})"))?;
        log::info!("added {dir} to the user's PATH");
        broadcast();
        Ok(true)
    }

    fn utf16_text(bytes: &[u8]) -> String {
        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16_lossy(&units).trim_end_matches('\0').to_string()
    }

    fn utf16_bytes(text: &str) -> Vec<u8> {
        text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }

    /// Tell running programs (Explorer, so the terminals it starts) that the environment changed.
    fn broadcast() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE};
        let name: Vec<u16> = "Environment".encode_utf16().chain([0]).collect();
        let mut result = 0usize;
        // SAFETY: `name` is a NUL-terminated UTF-16 string that outlives the call.
        unsafe {
            SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, name.as_ptr() as isize, SMTO_ABORTIFHUNG, 5000, &mut result);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn registry_text_round_trips() {
            let text = r"C:\a;%USERPROFILE%\.local\bin";
            assert_eq!(utf16_text(&utf16_bytes(text)), text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_entries() {
        assert!(same_dir(r"C:\Users\U\.local\bin\", r"c:\users\u\.local\bin"));
        assert!(!same_dir("", r"C:\x"));
        assert_eq!(appended(r"C:\a;", r"C:\b"), r"C:\a;C:\b");
        assert_eq!(appended("", r"C:\b"), r"C:\b");
    }

    #[test]
    fn a_bash_profile_the_user_has_is_not_hidden_by_a_new_one() {
        let has = |names: &'static [&'static str]| move |name: &str| names.contains(&name);
        assert_eq!(profile_name("/bin/zsh", has(&[".profile"])), ".zprofile");
        assert_eq!(profile_name("/bin/bash", has(&[])), ".bash_profile");
        assert_eq!(profile_name("/bin/bash", has(&[".profile"])), ".profile");
        assert_eq!(profile_name("/bin/bash", has(&[".profile", ".bash_login"])), ".bash_login");
        assert_eq!(profile_name("/bin/bash", has(&[".profile", ".bash_profile"])), ".bash_profile");
    }

    #[test]
    fn profiles_get_one_line() {
        let dir = std::env::temp_dir().join(format!("tta-path-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let profile = dir.join(".zprofile");
        std::fs::write(&profile, "export A=1").unwrap();
        assert!(add_to_profile(&profile).unwrap());
        assert!(!add_to_profile(&profile).unwrap()); // already there
        let text = std::fs::read_to_string(&profile).unwrap();
        assert_eq!(text, format!("export A=1\n\n{PROFILE_COMMENT}\n{PROFILE_LINE}\n"));
        assert!(add_to_profile(&dir.join(".bash_profile")).unwrap()); // a new file
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
