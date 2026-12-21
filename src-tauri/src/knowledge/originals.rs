//! The files `read` hands over as they are: saved on this computer, their path told to the model,
//! whose own tools open them (a picture or a scanned PDF it looks at, a workbook a script reads,
//! an archive a shell unpacks). What cannot be made into text goes this way, and any file that
//! `read` is asked for with `original: true` (the user's choice, 2026-12-01: what the MCP tools
//! give is not held to what Tachyon takes as an attachment).
//!
//! The server runs on the computer of the client that calls it, so a path is something every
//! client can use; the binary content MCP has for this is dropped by some clients, capped by
//! others. Pictures go inline as well (server/mcp.rs).
//!
//! These are copies of company files, so they do not stay: one is deleted a day after it was
//! saved, all of them when the app starts or quits (the watchdog does it after an app that was
//! killed).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use super::read::size_text;
use crate::attachments::sha256_hex;

/// How long a saved file stays.
const KEPT_FOR: Duration = Duration::from_secs(24 * 3600);
/// A saved file's name at most, in characters: the folder's path and this stay below the 260
/// that many Windows programs stop at.
const MAX_NAME: usize = 120;

tokio::task_local! {
    /// What the read in progress does with the file it fetches (read.rs sets it around a whole
    /// read; extract.rs asks it).
    pub(super) static HANDOVER: Arc<Handover>;
}

/// The folder the files are saved in (None: nowhere, and nothing is handed over).
#[derive(Debug, Default)]
pub struct Originals {
    dir: Option<PathBuf>,
}

impl Originals {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self { dir }
    }

    /// Delete the files saved more than a day ago.
    pub fn sweep(&self) {
        if let Some(dir) = &self.dir {
            sweep(dir, KEPT_FOR);
        }
    }

    /// Delete all of them (the app starts or quits).
    pub fn clear(&self) {
        if let Some(dir) = &self.dir {
            clear(dir);
        }
    }
}

/// Delete everything in `dir`, and `dir` when nothing is left in it. A file a program still
/// holds open stays (Windows), for the next time.
pub fn clear(dir: &Path) {
    sweep(dir, Duration::ZERO);
    let _ = std::fs::remove_dir(dir);
}

/// Each file has a folder of its own in `dir`: the ones whose file was written longer ago than
/// `kept_for` go.
fn sweep(dir: &Path, kept_for: Duration) {
    let Ok(folders) = std::fs::read_dir(dir) else { return };
    let now = SystemTime::now();
    for folder in folders.flatten() {
        let path = folder.path();
        let written = |path: &Path| std::fs::metadata(path).and_then(|meta| meta.modified()).ok();
        let files = std::fs::read_dir(&path).map(|files| files.flatten().filter_map(|file| written(&file.path())).max());
        // The newest file's time; an empty folder's own; what is no folder goes too.
        let newest = files.ok().flatten().or_else(|| written(&path));
        let old = newest.is_none_or(|at| now.duration_since(at).is_ok_and(|age| age >= kept_for));
        if old && std::fs::remove_dir_all(&path).is_err() {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// A file that was saved for the model's own tools.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub path: PathBuf,
    pub size: u64,
    /// Its media type when it is a picture models can look at (PNG, JPEG, GIF, WebP).
    pub picture: Option<&'static str>,
}

/// Why a file is handed over instead of its text.
pub(super) enum Why {
    /// The model asked for the file itself.
    Asked,
    /// Not a format that is made into text here.
    NotText,
    /// Nothing came out of the conversion (a scanned PDF).
    NoText,
    /// The conversion failed.
    Failed(String),
}

/// One read's handing over: where to, whether the file itself is asked for, and what was saved.
#[derive(Debug)]
pub(super) struct Handover {
    dir: Option<PathBuf>,
    /// `read` was called with `original: true`.
    pub wanted: bool,
    saved: Mutex<Option<Saved>>,
}

impl Handover {
    pub fn new(originals: &Originals, wanted: bool) -> Self {
        Self { dir: originals.dir.clone(), wanted, saved: Mutex::new(None) }
    }

    /// There is a folder to save in.
    pub fn open(&self) -> bool {
        self.dir.is_some()
    }

    /// What this read saved (or took from the kept texts, where the note of it is).
    pub fn saved(&self) -> Option<Saved> {
        self.saved.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set(&self, saved: Option<Saved>) {
        *self.saved.lock().unwrap_or_else(|e| e.into_inner()) = saved;
    }

    /// Save `bytes` as the file `name` of what `id` names (the same id: the same place, written
    /// over), and say where it is, in the words the model reads instead of the file's text.
    pub fn save(&self, id: &str, name: &str, bytes: &[u8], why: Why) -> Result<String, String> {
        let dir = self.dir.as_ref().ok_or("there is no folder to save files in")?;
        sweep(dir, KEPT_FOR);
        let kind = sniff(bytes);
        let folder = dir.join(&sha256_hex(&[id.as_bytes()])[..12]);
        let path = folder.join(file_name(name, kind.map(|(extension, _)| extension)));
        // An earlier file of this id under another name (it was renamed) goes.
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::write(&path, bytes))
            .map_err(|e| format!("cannot save {name} on this computer ({e})"))?;
        let saved = Saved { path, size: bytes.len() as u64, picture: kind.and_then(|(_, picture)| picture) };
        let text = note(&saved, &why);
        self.set(Some(saved));
        Ok(text)
    }
}

/// The file itself is asked for by the read in progress (its text is not to be worked on).
pub(super) fn wanted() -> bool {
    HANDOVER.try_with(|handover| handover.wanted && handover.open()).unwrap_or(false)
}

fn note(saved: &Saved, why: &Why) -> String {
    let reason = match why {
        Why::Asked => String::new(),
        Why::NotText => "This is not a kind of file that is made into text here, so the file itself is handed over.\n".into(),
        Why::NoText => "No text was found in this file (a scanned document, perhaps), so the file itself is handed over.\n".into(),
        Why::Failed(error) => format!("This file could not be made into text ({error}), so the file itself is handed over.\n"),
    };
    format!(
        "{reason}Saved on this computer: {} ({})\nOpen it with your own tools: a file reading tool shows pictures and PDFs, \
         a script or a shell command gets at any other format. It is a copy that is deleted a day from now: what is changed \
         in it does not reach the original.",
        saved.path.display(),
        size_text(saved.size).trim_start_matches(", "),
    )
}

/// What the first bytes say the file is: the extension its name should end in, and its media
/// type when it is a picture models take.
fn sniff(bytes: &[u8]) -> Option<(&'static str, Option<&'static str>)> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(("png", Some("image/png"))),
        [0xFF, 0xD8, 0xFF, ..] => Some(("jpg", Some("image/jpeg"))),
        [b'G', b'I', b'F', b'8', ..] => Some(("gif", Some("image/gif"))),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(("webp", Some("image/webp"))),
        [b'%', b'P', b'D', b'F', b'-', ..] => Some(("pdf", None)),
        _ => None,
    }
}

/// `name` as a file name every system takes: no folders, none of the characters Windows refuses,
/// not one of its device names, not too long, and ending in `extension` when it has none (tools
/// tell a picture or a PDF by it).
fn file_name(name: &str, extension: Option<&str>) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let clean: String = last.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
    let mut clean = clean.trim().trim_end_matches('.').trim_end().to_string();
    if clean.is_empty() {
        clean = "file".into();
    }
    let (stem, own) = match clean.rsplit_once('.') {
        Some((stem, own)) if !stem.is_empty() && own.chars().count() <= 16 => (stem.to_string(), Some(own.to_string())),
        _ => (clean.clone(), None),
    };
    let mut stem = stem;
    let device = stem.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let numbered = |prefix: &str| device.strip_prefix(prefix).is_some_and(|n| n.len() == 1 && n != "0" && n.bytes().all(|b| b.is_ascii_digit()));
    if ["CON", "PRN", "AUX", "NUL"].contains(&device.as_str()) || numbered("COM") || numbered("LPT") {
        stem.insert(0, '_');
    }
    let extension = own.or(extension.map(str::to_string));
    let room = MAX_NAME - extension.as_ref().map_or(0, |e| e.chars().count() + 1);
    let stem: String = stem.chars().take(room).collect();
    match extension {
        Some(extension) => format!("{stem}.{extension}"),
        None => stem,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::temp_dir;

    #[test]
    fn names_are_made_safe() {
        assert_eq!(file_name("設計書 v2.xlsx", None), "設計書 v2.xlsx");
        assert_eq!(file_name("a/b\\c:d?.png", None), "c_d_.png");
        assert_eq!(file_name("画面", Some("png")), "画面.png");
        assert_eq!(file_name("shot.PNG", Some("png")), "shot.PNG");
        assert_eq!(file_name("  ...  ", None), "file");
        assert_eq!(file_name("nul.txt", None), "_nul.txt");
        assert_eq!(file_name("com1", None), "_com1");
        assert_eq!(file_name("com10.txt", None), "com10.txt");
        assert_eq!(file_name(".gitignore", None), ".gitignore");
        let long = file_name(&format!("{}.docx", "あ".repeat(300)), None);
        assert_eq!(long.chars().count(), MAX_NAME);
        assert!(long.ends_with(".docx"));
    }

    #[test]
    fn a_file_is_saved_in_its_own_place_and_described() {
        let dir = temp_dir("originals");
        let handover = Handover::new(&Originals::new(Some(dir.clone())), false);
        let text = handover.save("jira-attachment:7", "screen", b"\x89PNG\r\n\x1a\n....", Why::NotText).unwrap();
        let saved = handover.saved().unwrap();
        assert_eq!(saved.picture, Some("image/png"));
        assert_eq!(saved.path.file_name().unwrap(), "screen.png");
        assert_eq!(std::fs::read(&saved.path).unwrap(), b"\x89PNG\r\n\x1a\n....");
        assert!(text.starts_with("This is not a kind of file"), "{text}");
        assert!(text.contains(&format!("Saved on this computer: {} (1 KB)", saved.path.display())), "{text}");

        // The same id again: the same folder, the earlier file gone.
        let asked = Handover::new(&Originals::new(Some(dir.clone())), true);
        let text = asked.save("jira-attachment:7", "screen v2.bin", b"data", Why::Asked).unwrap();
        assert!(text.starts_with("Saved on this computer: "), "{text}");
        let again = asked.saved().unwrap();
        assert_eq!((again.path.parent(), again.picture), (saved.path.parent(), None));
        assert!(!saved.path.exists() && again.path.exists());
        // Another id: another folder.
        asked.save("jira-attachment:8", "screen v2.bin", b"data", Why::Asked).unwrap();
        assert_ne!(asked.saved().unwrap().path.parent(), again.path.parent());

        // Nowhere to save: nothing is handed over.
        let nowhere = Handover::new(&Originals::default(), true);
        assert!(!nowhere.open() && nowhere.save("x", "y", b"z", Why::Asked).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn old_files_go_and_all_of_them_at_the_end() {
        let dir = temp_dir("originals-sweep");
        let originals = Originals::new(Some(dir.clone()));
        let handover = Handover::new(&originals, true);
        handover.save("a", "old.txt", b"old", Why::Asked).unwrap();
        let old = handover.saved().unwrap().path;
        handover.save("b", "new.txt", b"new", Why::Asked).unwrap();
        let new = handover.saved().unwrap().path;
        let long_ago = SystemTime::now() - KEPT_FOR - Duration::from_secs(60);
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(long_ago).unwrap();

        originals.sweep();
        assert!(!old.exists() && !old.parent().unwrap().exists());
        assert!(new.exists());

        std::fs::write(dir.join("stray.txt"), b"not in a folder").unwrap();
        originals.clear();
        assert!(!dir.exists());
        originals.clear(); // nothing there: nothing happens
    }
}
