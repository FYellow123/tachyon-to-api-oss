//! Reading a LevelDB folder another program has open (the Teams client's IndexedDB): the files are
//! only read, never locked or written, and the database itself is not opened.
//!
//! Every version of every record is handed out with its sequence number, in no order: the highest
//! one counts. Anything damaged or half written (the log's end) is passed over.

use std::io;
use std::path::{Path, PathBuf};

/// Bigger than any block or value there is: a damaged length must not take the memory.
const MAX_UNPACKED: usize = 256 * 1024 * 1024;
const LOG_BLOCK: usize = 32 * 1024;
const TABLE_FOOTER: usize = 48;

/// A place in some bytes; every read is None past the end.
#[derive(Clone, Copy)]
pub(super) struct Cursor<'a> {
    pub bytes: &'a [u8],
    pub at: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    pub fn byte(&mut self) -> Option<u8> {
        let byte = *self.bytes.get(self.at)?;
        self.at += 1;
        Some(byte)
    }

    pub fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    pub fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let taken = self.bytes.get(self.at..self.at.checked_add(count)?)?;
        self.at += count;
        Some(taken)
    }

    pub fn varint(&mut self) -> Option<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    /// A varint that is a length or a place.
    pub fn size(&mut self) -> Option<usize> {
        usize::try_from(self.varint()?).ok()
    }

    pub fn rest(&self) -> &'a [u8] {
        self.bytes.get(self.at..).unwrap_or_default()
    }
}

/// Snappy's raw format.
pub(super) fn unpack(packed: &[u8]) -> Option<Vec<u8>> {
    let mut input = Cursor::new(packed);
    let size = input.size().filter(|&size| size <= MAX_UNPACKED)?;
    let mut out: Vec<u8> = Vec::with_capacity(size.min(packed.len().saturating_mul(32)));
    while let Some(tag) = input.byte() {
        let high = usize::from(tag >> 2);
        let (length, offset) = match tag & 3 {
            0 => {
                let length = match high {
                    0..=59 => high,
                    _ => little(input.take(high - 59)?),
                };
                out.extend_from_slice(input.take(length.checked_add(1)?)?);
                continue;
            }
            1 => ((high & 7) + 4, (usize::from(tag >> 5) << 8) | usize::from(input.byte()?)),
            2 => (high + 1, little(input.take(2)?)),
            _ => (high + 1, little(input.take(4)?)),
        };
        let from = out.len().checked_sub(offset).filter(|_| offset > 0)?;
        if out.len() + length > size {
            return None;
        }
        // The copy may run into what it writes itself (a repeated pattern).
        for i in from..from + length {
            out.push(out[i]);
        }
    }
    (out.len() == size).then_some(out)
}

/// Up to eight bytes as a little-endian number.
pub(super) fn little(bytes: &[u8]) -> usize {
    bytes.iter().rev().fold(0, |value, &byte| (value << 8) | usize::from(byte))
}

/// The files of the folder that have records.
pub(super) fn files(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if matches!(path.extension().and_then(|e| e.to_str()), Some("ldb" | "sst" | "log")) {
            files.push(path);
        }
    }
    Ok(files)
}

/// Every record in one of the `files`: its key, its sequence number, and its value (None: deleted).
/// `NotFound` when the owner replaced the file meanwhile: start again.
pub(super) fn records(file: &Path, mut found: impl FnMut(&[u8], u64, Option<&[u8]>)) -> io::Result<()> {
    let bytes = std::fs::read(file)?;
    match file.extension().is_some_and(|e| e == "log") {
        true => log(&bytes, &mut found),
        false => drop(table(&bytes, &mut found)),
    }
    Ok(())
}

/// A sorted table: its index block names the data blocks.
fn table(file: &[u8], found: &mut impl FnMut(&[u8], u64, Option<&[u8]>)) -> Option<()> {
    let mut footer = Cursor { bytes: file, at: file.len().checked_sub(TABLE_FOOTER)? };
    let _filters = (footer.varint()?, footer.varint()?);
    let index = block(file, footer.size()?, footer.size()?)?;
    entries(&index, |_, place| {
        let mut place = Cursor::new(place);
        let data = place.size().zip(place.size()).and_then(|(at, size)| block(file, at, size));
        if let Some(data) = data {
            entries(&data, |key, value| {
                // The key ends with its sequence number and whether it is a value (1) or a deletion.
                let Some(split) = key.len().checked_sub(8) else { return };
                let trailer = little(&key[split..]) as u64;
                found(&key[..split], trailer >> 8, (trailer & 0xff == 1).then_some(value));
            });
        }
    });
    Some(())
}

fn block(file: &[u8], at: usize, size: usize) -> Option<std::borrow::Cow<'_, [u8]>> {
    let raw = file.get(at..at.checked_add(size)?)?;
    match file.get(at + size)? {
        0 => Some(raw.into()),
        1 => unpack(raw).map(Into::into),
        _ => None,
    }
}

/// A block's entries: each key is given as what it shares with the one before it, and the rest.
fn entries(block: &[u8], mut each: impl FnMut(&[u8], &[u8])) -> Option<()> {
    let restarts = little(block.get(block.len().checked_sub(4)?..)?);
    let end = block.len().checked_sub(4usize.checked_add(restarts.checked_mul(4)?)?)?;
    let mut at = Cursor::new(&block[..end]);
    let mut key: Vec<u8> = Vec::new();
    while at.at < end {
        let (shared, own, value) = (at.size()?, at.size()?, at.size()?);
        if shared > key.len() {
            return None;
        }
        key.truncate(shared);
        key.extend_from_slice(at.take(own)?);
        each(&key, at.take(value)?);
    }
    Some(())
}

/// The log of the newest writes: batches, cut into pieces that end with a 32 KB block.
fn log(file: &[u8], found: &mut impl FnMut(&[u8], u64, Option<&[u8]>)) {
    let mut batch: Vec<u8> = Vec::new();
    for block in file.chunks(LOG_BLOCK) {
        let mut at = Cursor::new(block);
        while let Some(head) = at.take(7) {
            let kind = head[6];
            let Some(piece) = at.take(little(&head[4..6])).filter(|_| (1..=4).contains(&kind)) else { break };
            // 1: whole, 2: first, 3: middle, 4: last.
            if kind <= 2 {
                batch.clear();
            }
            batch.extend_from_slice(piece);
            if kind == 1 || kind == 4 {
                writes(&batch, found);
            }
        }
    }
}

fn writes(batch: &[u8], found: &mut impl FnMut(&[u8], u64, Option<&[u8]>)) -> Option<()> {
    let mut at = Cursor::new(batch);
    let first = little(at.take(8)?) as u64;
    let count = little(at.take(4)?) as u64;
    for i in 0..count {
        let kind = at.byte()?;
        let size = at.size()?;
        let key = at.take(size)?;
        let value = match kind {
            1 => {
                let size = at.size()?;
                Some(at.take(size)?)
            }
            _ => None,
        };
        found(key, first.checked_add(i)?, value);
    }
    Some(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn varint(mut n: usize) -> Vec<u8> {
        let mut out = Vec::new();
        while n >= 0x80 {
            out.push(n as u8 | 0x80);
            n >>= 7;
        }
        out.push(n as u8);
        out
    }

    /// A log file that writes `records` from sequence number `first` on.
    pub fn log_of(first: u64, records: &[(Vec<u8>, Option<Vec<u8>>)]) -> Vec<u8> {
        let mut batch = first.to_le_bytes().to_vec();
        batch.extend((records.len() as u32).to_le_bytes());
        for (key, value) in records {
            batch.push(u8::from(value.is_some()));
            batch.extend(varint(key.len()));
            batch.extend(key);
            if let Some(value) = value {
                batch.extend(varint(value.len()));
                batch.extend(value);
            }
        }
        let mut file: Vec<u8> = Vec::new();
        let mut rest = &batch[..];
        let mut start = true;
        while !rest.is_empty() {
            let room = LOG_BLOCK - file.len() % LOG_BLOCK;
            if room < 8 {
                file.resize(file.len() + room, 0);
                continue;
            }
            let (piece, more) = rest.split_at(rest.len().min(room - 7));
            let kind = match (start, more.is_empty()) {
                (true, true) => 1,
                (true, false) => 2,
                (false, false) => 3,
                (false, true) => 4,
            };
            file.extend([0; 4]);
            file.extend((piece.len() as u16).to_le_bytes());
            file.push(kind);
            file.extend(piece);
            (rest, start) = (more, false);
        }
        file
    }

    fn read(folder: &Path) -> Vec<(Vec<u8>, u64, Option<Vec<u8>>)> {
        let mut all = Vec::new();
        for file in files(folder).unwrap() {
            records(&file, |key, seq, value| all.push((key.to_vec(), seq, value.map(<[u8]>::to_vec)))).unwrap();
        }
        all.sort();
        all
    }

    #[test]
    fn logs_and_tables_are_read() {
        let folder = std::env::temp_dir().join(format!("tta-teams-store-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // A value longer than a block of the log is in pieces.
        let long = vec![7u8; 80_000];
        std::fs::write(folder.join("000005.log"), log_of(40, &[(b"a".to_vec(), Some(long.clone())), (b"b".to_vec(), None)])).unwrap();
        // One data block (keys "ab" and "ac", the second sharing "a"), uncompressed, then the index.
        let key = |name: &str, seq: u64, kind: u64| [name.as_bytes(), &(seq << 8 | kind).to_le_bytes()].concat();
        let entry = |shared: usize, own: &[u8], value: &[u8]| [varint(shared), varint(own.len()), varint(value.len()), own.to_vec(), value.to_vec()].concat();
        let ends = [0u32.to_le_bytes(), 1u32.to_le_bytes()].concat();
        let data = [entry(0, &key("ab", 3, 1), b"x"), entry(1, &key("ac", 4, 0)[1..], b""), ends.clone()].concat();
        let index = [entry(0, &key("ad", 1, 1), &[varint(0), varint(data.len())].concat()), ends].concat();
        let mut file = [data.clone(), vec![0; 5], index.clone(), vec![0; 5]].concat();
        let mut footer = [varint(0), varint(0), varint(data.len() + 5), varint(index.len())].concat();
        footer.resize(TABLE_FOOTER, 0);
        file.extend(footer);
        std::fs::write(folder.join("000004.ldb"), &file).unwrap();
        // Damaged files are passed over, whatever is wrong with them.
        std::fs::write(folder.join("000003.ldb"), &file[..file.len() - 9]).unwrap();
        std::fs::write(folder.join("000002.ldb"), b"short").unwrap();
        std::fs::write(folder.join("LOCK"), b"").unwrap();
        let expected = vec![
            (b"a".to_vec(), 40, Some(long)),
            (b"ab".to_vec(), 3, Some(b"x".to_vec())),
            (b"ac".to_vec(), 4, None),
            (b"b".to_vec(), 41, None),
        ];
        assert_eq!(read(&folder), expected);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn snappy_is_unpacked_and_damage_refused() {
        // "abcabcabcabc!": a literal "abc", a copy of 9 from 3 back, a literal "!".
        let packed = [13, 2 << 2, b'a', b'b', b'c', (5 << 2) | 1, 3, 0, b'!'];
        assert_eq!(unpack(&packed).as_deref(), Some(&b"abcabcabcabc!"[..]));
        assert_eq!(unpack(&packed[..5]), None); // cut off
        assert_eq!(unpack(&[4, 1, 9]), None); // copies from before the start
        assert_eq!(unpack(&[0xff, 0xff, 0xff, 0xff, 0xff, 0x7f]), None); // an absurd size
    }
}
