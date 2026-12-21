//! Zip files, from any source (attachments, shared files, repository files, the file server):
//! `read` lists what is in one, and reads a file in it by the zip's id + "!/" + its path there
//! ("…!/a.zip!/b.txt" for a zip in a zip). Names are UTF-8 when they decode as such, else
//! Shift_JIS: Japanese Windows writes them so, without the zip's UTF-8 flag.

use std::io::{Cursor, Read};

use super::{too_big, Job, MAX_DOWNLOAD};
use crate::knowledge::read::size_text;

/// Files listed for one zip at most.
const MAX_LISTED: usize = 2000;
/// Zips in zips that are still opened.
const MAX_DEPTH: usize = 8;

tokio::task_local! {
    /// The zip part of the id `read` was given, for the conversion of what it downloads
    /// (read.rs sets it around a whole read).
    pub(in crate::knowledge) static ARCHIVE: Archive;
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::knowledge) struct Archive {
    /// The id without the zip part: the files in the zip are "<id>!/<path>".
    pub id: String,
    /// The path in the zip after "!/" (None: list the zip); "!/" in it again goes into a zip in
    /// the zip.
    pub entry: Option<String>,
}

/// "<id>!/<path>" as the id and the path in the zip.
pub(in crate::knowledge) fn split(id: &str) -> (&str, Option<&str>) {
    match id.split_once("!/") {
        Some((id, entry)) => (id, Some(entry)),
        None => (id, None),
    }
}

pub(super) fn is_zip(ext: &str, mime: &str, bytes: &[u8]) -> bool {
    let mime_zip = matches!(mime, "application/zip" | "application/x-zip-compressed" | "application/x-zip");
    bytes.starts_with(b"PK\x03\x04") && (ext == "zip" || mime_zip)
}

struct Entry {
    index: usize,
    path: String,
    size: u64,
    folder: bool,
    encrypted: bool,
}

/// The list of what is in the zip `name`, or the text of the file `job.archive.entry` in it.
pub(super) fn read(name: &str, bytes: &[u8], job: &Job) -> Result<String, String> {
    let archive = job.archive;
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("cannot open {name} ({e})"))?;
    let entries: Vec<Entry> = (0..zip.len())
        .filter_map(|index| {
            let file = zip.by_index_raw(index).ok()?;
            Some(Entry { index, path: decode_name(file.name_raw()), size: file.size(), folder: file.is_dir(), encrypted: file.encrypted() })
        })
        .collect();
    let id = archive.map(|a| a.id.as_str()).filter(|id| !id.is_empty());
    let Some(entry) = archive.and_then(|a| a.entry.as_deref()).map(|e| e.trim_matches('/')).filter(|e| !e.is_empty()) else {
        return Ok(list(&entries, id, ""));
    };
    // Each zip in a zip is read inside the call that read the one around it: an id that goes
    // down without end would run the thread out of stack, which ends the whole app.
    if entry.matches("!/").count() >= MAX_DEPTH {
        return Err(format!("{name}: zip files more than {MAX_DEPTH} deep in each other are not read"));
    }
    let (here, deeper) = match entry.split_once("!/") {
        Some((here, deeper)) => (here.trim_matches('/'), Some(deeper)),
        None => (entry, None),
    };
    let Some(file) = entries.iter().find(|e| !e.folder && e.path.trim_matches('/') == here) else {
        // A folder in the zip: what is under it.
        let prefix = format!("{here}/");
        if entries.iter().any(|e| e.path.starts_with(&prefix)) {
            return Ok(list(&entries, id, &prefix));
        }
        return Err(format!("{name} has no file {here:?}: read the zip itself (without !/…) for what is in it"));
    };
    if file.encrypted {
        return Err(format!("{here} in {name} is encrypted (password-protected)"));
    }
    if file.size > MAX_DOWNLOAD as u64 {
        return Err(too_big());
    }
    let mut data = Vec::new();
    let opened = zip.by_index(file.index).map_err(|e| format!("cannot open {here} in {name} ({e})"))?;
    opened.take(MAX_DOWNLOAD as u64 + 1).read_to_end(&mut data).map_err(|e| format!("cannot unpack {here} from {name} ({e})"))?;
    if data.len() > MAX_DOWNLOAD {
        return Err(too_big());
    }
    let inner = Archive { id: format!("{}!/{here}", id.unwrap_or(name)), entry: deeper.map(str::to_string) };
    let file_name = here.rsplit('/').next().unwrap_or(here);
    let text = super::to_text_in(file_name, None, data.into(), &Job { archive: Some(&inner), ..*job })?;
    Ok(format!("## {here} (in {name})\n\n{text}"))
}

/// The files under `prefix` with their ids (when the zip's id is known).
fn list(entries: &[Entry], id: Option<&str>, prefix: &str) -> String {
    let files: Vec<&Entry> = entries.iter().filter(|e| !e.folder && e.path.starts_with(prefix)).collect();
    let mut text = format!("A zip file: {} file(s){}\n", files.len(), if prefix.is_empty() { String::new() } else { format!(" in {prefix}") });
    // The id once, not on every line: zips of test evidence hold hundreds of files.
    match id {
        Some(id) => text.push_str(&format!("Read a file in it with the id {id}!/<its path below>.\n")),
        None => text.push_str("Read a file in it with this file's id followed by !/ and its path below.\n"),
    }
    text.push('\n');
    for e in files.iter().take(MAX_LISTED) {
        let size = size_text(e.size);
        let locked = if e.encrypted { ", encrypted" } else { "" };
        text.push_str(&format!("- {} ({}{locked})\n", e.path, size.trim_start_matches(", ")));
    }
    if files.len() > MAX_LISTED {
        text.push_str(&format!("\n(Only the first {MAX_LISTED} are listed: read a folder in the zip, …!/<folder>, for the rest.)\n"));
    }
    text
}

fn decode_name(raw: &[u8]) -> String {
    match std::str::from_utf8(raw) {
        Ok(name) => name.to_string(),
        Err(_) => encoding_rs::SHIFT_JIS.decode(raw).0.into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn zip_of(files: &[(&[u8], &[u8])]) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        let mut writer = zip::ZipWriter::new(&mut out);
        for (name, data) in files {
            writer.start_file(String::from_utf8_lossy(name).into_owned(), SimpleFileOptions::default()).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
        out.into_inner()
    }

    #[test]
    fn a_zip_is_listed_and_its_files_read() {
        let inner = zip_of(&[(b"deep.txt", b"in the inner zip")]);
        let bytes = zip_of(&[(b"log/a.log", b"line one\nline two\n"), (b"\xe7\xb5\x90\xe6\x9e\x9c.csv", b"x,y\n"), (b"inner.zip", &inner)]);
        let at = |entry: Option<&str>| Archive { id: "confluence:9".into(), entry: entry.map(str::to_string) };
        let read = |name: &str, bytes: Vec<u8>, archive: Option<&Archive>| super::read(name, &bytes, &Job { archive, handover: None });

        let listing = read("t.zip", bytes.clone(), Some(&at(None))).unwrap();
        assert!(listing.starts_with("A zip file: 3 file(s)\nRead a file in it with the id confluence:9!/<its path below>.\n\n- log/a.log (1 KB)\n"), "{listing}");
        assert!(listing.contains("- 結果.csv (1 KB)\n"), "{listing}");

        let log = read("t.zip", bytes.clone(), Some(&at(Some("log/a.log")))).unwrap();
        assert_eq!(log, "## log/a.log (in t.zip)\n\nline one\nline two\n");
        let folder = read("t.zip", bytes.clone(), Some(&at(Some("log")))).unwrap();
        assert!(folder.contains("1 file(s) in log/") && folder.contains("- log/a.log"), "{folder}");
        let nested = read("t.zip", bytes.clone(), Some(&at(Some("inner.zip")))).unwrap();
        assert!(nested.contains("the id confluence:9!/inner.zip!/<its path below>") && nested.contains("- deep.txt (1 KB)"), "{nested}");
        let deep = read("t.zip", bytes.clone(), Some(&at(Some("inner.zip!/deep.txt")))).unwrap();
        assert!(deep.ends_with("in the inner zip"), "{deep}");
        assert!(read("t.zip", bytes.clone(), Some(&at(Some("nope.txt")))).unwrap_err().contains("has no file"));
        // An id that goes down zip after zip is refused before any of them is opened.
        let endless = "inner.zip!/".repeat(MAX_DEPTH) + "deep.txt";
        assert!(read("t.zip", bytes.clone(), Some(&at(Some(&endless)))).unwrap_err().contains("deep in each other"));
        // Without an id (no read around it): the list says how ids are made.
        assert!(read("t.zip", bytes, None).unwrap().contains("followed by !/"));
    }

    #[test]
    fn shift_jis_names_are_decoded() {
        let (sjis, _, _) = encoding_rs::SHIFT_JIS.encode("証跡.txt");
        assert_eq!(decode_name(&sjis), "証跡.txt");
        assert_eq!(decode_name("ログ.txt".as_bytes()), "ログ.txt");
        assert_eq!(split("smb:a/b.zip!/c/d.txt"), ("smb:a/b.zip", Some("c/d.txt")));
        assert_eq!(split("jira:X-1"), ("jira:X-1", None));
    }
}
