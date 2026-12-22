//! Windows' registry: the uninstall entries of installed apps (per user and per machine, both
//! registry views), the user's package of Codex's desktop app, and the PATH saved for new processes.

use std::path::PathBuf;

use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};
use winreg::{RegKey, HKEY};

use super::detect::UninstallEntry;

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
/// The packages (MSIX) the user has, by their full names.
const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
const MACHINE_ENVIRONMENT: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";

/// The hives and views an uninstall entry can be in; the name is the start of its key.
const PLACES: [(HKEY, u32, &str); 3] = [
    // HKCU's Software is the same in both views.
    (HKEY_CURRENT_USER, KEY_WOW64_64KEY, "HKCU"),
    (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY, "HKLM64"),
    (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY, "HKLM32"),
];

pub(super) fn entries() -> Vec<UninstallEntry> {
    let mut found = Vec::new();
    for (hive, view, name) in PLACES {
        let Ok(root) = RegKey::predef(hive).open_subkey_with_flags(UNINSTALL, KEY_READ | view) else { continue };
        for sub in root.enum_keys().flatten() {
            let Ok(key) = root.open_subkey_with_flags(&sub, KEY_READ | view) else { continue };
            let value = |name: &str| key.get_value::<String, _>(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
            let Some(display) = value("DisplayName") else { continue };
            found.push(UninstallEntry {
                key: format!("{name}|{sub}"),
                name: display,
                version: value("DisplayVersion"),
                location: value("InstallLocation"),
                uninstall: value("UninstallString"),
                quiet_uninstall: value("QuietUninstallString"),
            });
        }
    }
    found.extend(packages(super::codex::PACKAGE));
    found
}

/// The user's packages named `name`: "OpenAI.Codex_26.1215.9514.0_x64__2p2nqsd0c76g0".
fn packages(name: &str) -> Vec<UninstallEntry> {
    let Ok(root) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(PACKAGES, KEY_READ) else { return Vec::new() };
    let entry = |full: String| {
        let version = full.strip_prefix(name)?.strip_prefix('_')?.split('_').next()?.to_string();
        let folder: String = root.open_subkey_with_flags(&full, KEY_READ).ok()?.get_value("PackageRootFolder").ok()?;
        // An entry can outlive its package.
        std::path::Path::new(&folder).exists().then(|| UninstallEntry { name: name.into(), version: Some(version), location: Some(folder), ..Default::default() })
    };
    root.enum_keys().flatten().filter_map(entry).collect()
}

/// The uninstall entry `key` (from entries) is still there.
pub(super) fn exists(key: &str) -> bool {
    let Some((name, sub)) = key.split_once('|') else { return false };
    let Some((hive, view, _)) = PLACES.into_iter().find(|(_, _, n)| *n == name) else { return false };
    RegKey::predef(hive).open_subkey_with_flags(format!(r"{UNINSTALL}\{sub}"), KEY_READ | view).is_ok()
}

/// The user's and the machine's PATH as saved now (a running app keeps the PATH it started with).
pub(super) fn path_dirs() -> Vec<PathBuf> {
    let user = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", KEY_READ);
    let machine = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(MACHINE_ENVIRONMENT, KEY_READ);
    [user, machine]
        .into_iter()
        .flatten()
        .filter_map(|key| key.get_value::<String, _>("Path").ok())
        .flat_map(|path| path.split(';').map(expand).collect::<Vec<_>>())
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// %NAME% references in a REG_EXPAND_SZ value, from the app's environment.
fn expand(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text.trim();
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(value) => out.push_str(&value),
                    Err(_) => out.push_str(&format!("%{name}%")),
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_environment_references() {
        let home = std::env::var("USERPROFILE").unwrap();
        assert_eq!(expand(r"%USERPROFILE%\.local\bin"), format!(r"{home}\.local\bin"));
        assert_eq!(expand("%TTA_NO_SUCH_VAR%\\x"), "%TTA_NO_SUCH_VAR%\\x");
        assert_eq!(expand("50%"), "50%");
    }

    #[test]
    fn reads_the_registry() {
        // Something is always installed; the keys found are found again.
        let all = entries();
        if let Some(entry) = all.first() {
            assert!(exists(&entry.key));
        }
        assert!(!exists("HKCU|tta-no-such-key"));
        assert!(!path_dirs().is_empty());
    }
}
