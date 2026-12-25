//! The index of one share: the name of every folder and file, for the search by name (the
//! server has no search of its own, and walking millions of files takes many minutes).
//!
//! One zstd-compressed text file per share, tab-separated, a line per folder or file:
//!
//!   I  <version>  <share>
//!   D  <depth>  <modified, ms, hex>  <name>  [<folded name>]    a folder; depth 0 is the share
//!   F  <size, hex>  <modified, s, hex>  <name>  [<folded name>] a file of the folder above
//!   E                                                           the end: the walk finished
//!
//! Folders come depth first, a folder's files right after it, then its subfolders sorted by name.
//! So a search reads the file once from start to end with only the path to the current folder in
//! memory.
//!
//! The walk is a full one every time, and what takes its time is the server answering one listing
//! per folder. So a few threads list the folders (`Crawl`), each putting the subfolders it finds
//! in the queue itself, the folder that comes first in the file always next; one thread writes
//! what they found in order. Listing only the folders that changed was tried first (2026-11-10)
//! and dropped: whether
//! a folder changed must be asked of the folder itself (NTFS keeps a copy of a folder's times in
//! the folder above and brings it up to date late, so the listing of the folder above may give an
//! old time), and asking costs the server about as much as listing it: the second walk of the real
//! server took 15 minutes after 21 for the first.

mod walk;

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use super::shares::Share;

pub use walk::build;

const VERSION: &str = "1";
const LEVEL: i32 = 9;
/// What was written reaches the file at least this often: a search can read an index that is
/// still being built.
const FLUSH_EVERY: Duration = Duration::from_secs(5);

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Totals {
    pub folders: u64,
    pub files: u64,
}

/// A walk in progress, shared with whoever watches or stops it.
#[derive(Debug, Default)]
pub struct Progress {
    /// Folders and files written so far.
    pub entries: AtomicU64,
    pub stop: AtomicBool,
}

/// What names and queries are compared as: full-width letters and digits and half-width kana in
/// their usual form (NFKC), lower case.
pub fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    text.nfkc().flat_map(char::to_lowercase).collect()
}

struct Writer {
    out: BufWriter<zstd::stream::write::Encoder<'static, File>>,
    flushed: Instant,
    totals: Totals,
}

impl Writer {
    fn create(path: &Path, share: &str) -> std::io::Result<Self> {
        let mut out = BufWriter::with_capacity(1 << 16, zstd::stream::write::Encoder::new(File::create(path)?, LEVEL)?);
        writeln!(out, "I\t{VERSION}\t{share}")?;
        Ok(Self { out, flushed: Instant::now(), totals: Totals::default() })
    }

    fn folder(&mut self, depth: u32, modified: u64, name: &str) -> std::io::Result<()> {
        self.totals.folders += 1;
        write!(self.out, "D\t{depth}\t{modified:x}\t{name}")?;
        self.end_line(name)?;
        if self.flushed.elapsed() >= FLUSH_EVERY {
            self.out.flush()?;
            self.flushed = Instant::now();
        }
        Ok(())
    }

    fn file(&mut self, size: u64, modified: u64, name: &str) -> std::io::Result<()> {
        self.totals.files += 1;
        write!(self.out, "F\t{size:x}\t{modified:x}\t{name}")?;
        self.end_line(name)
    }

    fn end_line(&mut self, name: &str) -> std::io::Result<()> {
        let folded = fold(name);
        if folded != name {
            write!(self.out, "\t{folded}")?;
        }
        self.out.write_all(b"\n")
    }

    fn finish(self) -> std::io::Result<Totals> {
        let Self { mut out, totals, .. } = self;
        out.write_all(b"E\n")?;
        let file = out.into_inner().map_err(|e| e.into_error())?.finish()?;
        file.sync_all()?;
        Ok(totals)
    }
}

enum Record<'a> {
    Folder { depth: u32, modified: u64, name: &'a str, folded: &'a str },
    File { size: u64, modified: u64, name: &'a str, folded: &'a str },
    End,
}

fn parse(line: &str) -> Option<Record<'_>> {
    let mut parts = line.split('\t');
    let hex = |text: Option<&str>| u64::from_str_radix(text?, 16).ok();
    match parts.next()? {
        "D" => {
            let depth = parts.next()?.parse().ok()?;
            let modified = hex(parts.next())?;
            let name = parts.next()?;
            Some(Record::Folder { depth, modified, name, folded: parts.next().unwrap_or(name) })
        }
        "F" => {
            let (size, modified) = (hex(parts.next())?, hex(parts.next())?);
            let name = parts.next()?;
            Some(Record::File { size, modified, name, folded: parts.next().unwrap_or(name) })
        }
        "E" => Some(Record::End),
        _ => None,
    }
}

struct Reader {
    input: BufReader<zstd::stream::read::Decoder<'static, BufReader<File>>>,
    line: String,
}

impl Reader {
    /// The index at `path`; None when it is no index this version reads.
    fn open(path: &Path) -> Option<Self> {
        let input = BufReader::with_capacity(1 << 16, zstd::stream::read::Decoder::new(File::open(path).ok()?).ok()?);
        let mut reader = Self { input, line: String::new() };
        let mut head = reader.next()?.split('\t');
        matches!((head.next(), head.next(), head.next()), (Some("I"), Some(VERSION), Some(_))).then_some(reader)
    }

    /// The next line; None at the end, which is also where an index still being written stops
    /// (its last block or line may be half there).
    fn next(&mut self) -> Option<&str> {
        self.line.clear();
        match self.input.read_line(&mut self.line) {
            Ok(n) if n > 0 && self.line.ends_with('\n') => Some(&self.line[..self.line.len() - 1]),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// How many of the words its own name has.
    pub words: u32,
    /// Seconds since 1970.
    pub modified: u64,
    /// None: a folder.
    pub size: Option<u64>,
    /// From the share down: "share/folder/name".
    pub path: String,
}

/// The best first: more of the words in the name itself, then the newest.
pub fn sort(hits: &mut [Hit]) {
    hits.sort_by(|a, b| (b.words, b.modified).cmp(&(a.words, a.modified)).then_with(|| a.path.cmp(&b.path)));
}

#[derive(Debug, Default)]
pub struct Found {
    /// Everything that matches; `hits` are the best of them.
    pub total: u64,
    pub hits: Vec<Hit>,
    /// What the index holds.
    pub entries: Totals,
    /// False for an index still being built.
    pub complete: bool,
}

/// The folders and files of the index at `path` that match: the path (from the share's name down)
/// has every one of `words` (folded, 32 at most), and the name itself at least one. Blocking.
pub fn scan(path: &Path, words: &[String], limit: usize) -> Option<Found> {
    let mut reader = Reader::open(path)?;
    let all = words.iter().enumerate().fold(0u32, |mask, (i, _)| mask | 1 << i);
    let has = |folded: &str| words.iter().enumerate().filter(|(_, word)| folded.contains(word.as_str())).fold(0u32, |mask, (i, _)| mask | 1 << i);
    let mut found = Found::default();
    // Per folder from the share down to the current one: its name, and the words the path to it has.
    let mut names: Vec<String> = Vec::new();
    let mut above: Vec<u32> = Vec::new();
    let mut floor: Option<(u32, u64)> = None; // once `limit` hits are kept: what another has to beat
    let mut offer = |hits: &mut Vec<Hit>, words: u32, modified: u64, size: Option<u64>, path: &dyn Fn() -> String| {
        if floor.is_some_and(|floor| (words, modified) <= floor) {
            return;
        }
        hits.push(Hit { words, modified, size, path: path() });
        if hits.len() >= limit * 2 + 32 {
            sort(hits);
            hits.truncate(limit);
            floor = hits.last().map(|hit| (hit.words, hit.modified));
        }
    };
    while let Some(line) = reader.next() {
        match parse(line) {
            Some(Record::Folder { depth, modified, name, folded }) => {
                let depth = depth as usize;
                if depth > names.len() {
                    break; // not an index this code wrote
                }
                names.truncate(depth);
                above.truncate(depth);
                let (inherited, own) = (above.last().copied().unwrap_or(0), has(folded));
                names.push(name.to_string());
                above.push(inherited | own);
                found.entries.folders += 1;
                if depth > 0 && own != 0 && inherited | own == all {
                    found.total += 1;
                    offer(&mut found.hits, own.count_ones(), modified / 1000, None, &|| names.join("/"));
                }
            }
            Some(Record::File { size, modified, name, folded }) => {
                found.entries.files += 1;
                let (inherited, own) = (above.last().copied().unwrap_or(0), has(folded));
                if own != 0 && inherited | own == all {
                    found.total += 1;
                    offer(&mut found.hits, own.count_ones(), modified, Some(size), &|| format!("{}/{name}", names.join("/")));
                }
            }
            Some(Record::End) => {
                found.complete = true;
                break;
            }
            None => break,
        }
    }
    sort(&mut found.hits);
    found.hits.truncate(limit);
    Some(found)
}

#[cfg(test)]
pub(super) mod tests;
