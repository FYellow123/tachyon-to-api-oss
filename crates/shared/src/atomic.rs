//! Replacing a file's content in one step: whoever reads it (or finds it after the app was
//! killed) gets the old content or the new one, never half of it. For the files that must not be
//! lost: the clients' config files, the app's settings, the lists of what a killed run left.

use std::io::Write;
use std::path::{Path, PathBuf};

/// Write `bytes` to `path` (making its folder): into a new file beside it, which then takes its
/// place. A link is written through (the file it points to is replaced, the link stays), the
/// file keeps its permissions, and a file that may not be written is not replaced either.
pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let target = match std::fs::canonicalize(path) {
        Ok(target) => target,
        // A link to a file that is not there yet: written through, which makes the file.
        Err(_) if path.is_symlink() => return std::fs::write(path, bytes),
        Err(_) => path.to_path_buf(),
    };
    let existing = std::fs::metadata(&target).ok();
    if existing.is_some() {
        std::fs::OpenOptions::new().write(true).open(&target)?; // read-only, locked: refused as before
    }
    let temp = beside(&target);
    if let Err(e) = write_new(&temp, bytes) {
        let _ = std::fs::remove_file(&temp);
        // In place only where the folder takes no new file. Any other failure (a full disk, a
        // failing one) would fail in place too, after cutting the file off: it stays as it is.
        return match e.kind() {
            std::io::ErrorKind::PermissionDenied => std::fs::write(&target, bytes),
            _ => Err(e),
        };
    }
    if let Some(existing) = &existing {
        let _ = std::fs::set_permissions(&temp, existing.permissions());
    }
    if std::fs::rename(&temp, &target).is_err() {
        // The file cannot be replaced while another program has it open (Windows): in place,
        // the only way left.
        let _ = std::fs::remove_file(&temp);
        return std::fs::write(&target, bytes);
    }
    Ok(())
}

/// The new file, the user's alone for now (a settings file holds tokens).
fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// A name in the same folder (the same volume: only there can a file take another's place).
/// Always the same one: what a write that was killed left there is taken over by the next.
fn beside(target: &Path) -> PathBuf {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    target.with_file_name(format!(".{name}.tmp"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::temp_dir;

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_file_is_made_and_replaced_and_nothing_else_is_left() {
        let dir = temp_dir("atomic");
        let file = dir.join("deep").join("a.json");
        write(&file, b"one").unwrap();
        write(&file, b"two, longer").unwrap();
        write(&file, b"3").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"3");
        assert_eq!(names(file.parent().unwrap()), ["a.json"]);
    }

    #[cfg(unix)]
    #[test]
    fn links_and_permissions_stay_and_a_read_only_file_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("atomic-unix");
        let (real, link) = (dir.join("real.json"), dir.join("link.json"));
        std::fs::write(&real, "old").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        write(&link, b"new").unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);

        // A link to a file that is not there yet makes that file.
        let (later, to_later) = (dir.join("later.json"), dir.join("to-later.json"));
        std::os::unix::fs::symlink(&later, &to_later).unwrap();
        write(&to_later, b"made").unwrap();
        assert!(std::fs::symlink_metadata(&to_later).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&later).unwrap(), "made");
        std::fs::remove_file(&later).unwrap();
        std::fs::remove_file(&to_later).unwrap();

        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o400)).unwrap();
        assert_eq!(write(&real, b"no").unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
        assert_eq!(names(&dir), ["link.json", "real.json"]);
    }
}
