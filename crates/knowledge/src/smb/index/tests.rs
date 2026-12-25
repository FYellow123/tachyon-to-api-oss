use super::*;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

/// A folder of its own under the temp directory, removed when dropped.
pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("tta-smb-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// Create the file (and the folders above it).
    pub fn file(&self, path: &str, content: &str) -> PathBuf {
        let full = self.0.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(&full, content).unwrap();
        full
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn share(temp: &Temp, name: &str) -> Share {
    std::fs::create_dir_all(temp.0.join(name)).unwrap();
    Share { name: name.into(), root: temp.0.join(name) }
}

/// The index's lines without the folders' times.
fn lines(index: &Path) -> Vec<String> {
    let text = String::from_utf8(zstd::decode_all(File::open(index).unwrap()).unwrap()).unwrap();
    let line = |line: &str| match line.split('\t').collect::<Vec<_>>().as_slice() {
        ["D", depth, _, name @ ..] => format!("D {depth} {}", name.join(" ")),
        other => other.join(" "),
    };
    text.lines().map(line).collect()
}

fn words(query: &str) -> Vec<String> {
    fold(query).split_whitespace().map(str::to_string).collect()
}

fn paths(found: &Found) -> Vec<&str> {
    found.hits.iter().map(|hit| hit.path.as_str()).collect()
}

#[test]
fn names_are_found_by_every_word_of_the_path() {
    let temp = Temp::new();
    temp.file("共有/QRGW/設計/基本設計書_v1.xlsx", "x");
    temp.file("共有/QRGW/設計/ＱＲＧＷ詳細設計書.PDF", "xx");
    temp.file("共有/QRGW/議事録/2026-01 定例.docx", "x");
    temp.file("共有/経理/設計書の書き方.txt", "x");
    temp.file("共有/経理/Thumbs.db", "x");
    temp.file("共有/経理/~$設計書の書き方.txt", "x");
    let index = temp.0.join("s.idx");
    let totals = build(&share(&temp, "共有"), &index, 2, &Progress::default()).unwrap();
    assert_eq!(totals, Totals { folders: 5, files: 4 });

    // A word in a folder above counts, but the name itself must have one of them.
    let found = scan(&index, &words("qrgw 設計書"), 10).unwrap();
    assert!(found.complete);
    assert_eq!(found.entries, totals);
    assert_eq!(found.total, 2);
    // Both words in the name (full-width, folded) before one of them.
    assert_eq!(paths(&found), ["共有/QRGW/設計/ＱＲＧＷ詳細設計書.PDF", "共有/QRGW/設計/基本設計書_v1.xlsx"]);
    assert_eq!(found.hits[0].size, Some(2));

    // Folders are found too; what is in them is not listed for their name alone.
    let found = scan(&index, &words("QRGW"), 10).unwrap();
    assert_eq!(found.total, 2);
    assert!(paths(&found).contains(&"共有/QRGW") && found.hits.iter().any(|hit| hit.size.is_none()));
    // The share's name is part of the path.
    assert_eq!(scan(&index, &words("共有 .pdf"), 10).unwrap().total, 1);
    assert_eq!(scan(&index, &words("thumbs"), 10).unwrap().total, 0);
    assert_eq!(scan(&index, &words("設計"), 1).unwrap().hits.len(), 1);
    assert_eq!(scan(&index, &words("設計"), 1).unwrap().total, 4);
}

#[test]
fn folders_listed_side_by_side_are_written_in_order() {
    let temp = Temp::new();
    // Many subfolders, some with folders of their own.
    const WIDE: usize = 70;
    for i in 0..WIDE {
        temp.file(&format!("s/wide/{i:03}/file-{i}.txt"), "x");
        if i % 7 == 0 {
            temp.file(&format!("s/wide/{i:03}/below/deep/leaf.txt"), "x");
        }
    }
    temp.file("s/a/one.txt", "1");
    temp.file("s/z/last.txt", "2");
    let share = share(&temp, "s");
    let (one, many) = (temp.0.join("1.idx"), temp.0.join("8.idx"));
    let progress = Progress::default();
    let totals = build(&share, &one, 1, &progress).unwrap();
    assert_eq!(totals.files as usize, WIDE + WIDE.div_ceil(7) + 2);
    assert_eq!(build(&share, &many, 8, &progress).unwrap(), totals);
    assert_eq!(progress.entries.load(Ordering::Relaxed), 2 * (totals.folders + totals.files));
    let single = lines(&one);
    let lines = lines(&many);
    assert_eq!(lines, single);
    assert_eq!(lines[..3], ["I 1 s", "D 0 s", "D 1 a"]);
    assert!(lines[3].starts_with("F 1 ") && lines[3].ends_with(" one.txt"), "{}", lines[3]);
    assert_eq!(lines.last().map(String::as_str), Some("E"));
    // Depth first, sorted: 000 with what is below it, then 001.
    let at = |line: &str| lines.iter().position(|l| l == line).unwrap();
    assert!(at("D 2 000") < at("D 3 below") && at("D 3 below") < at("D 4 deep") && at("D 4 deep") < at("D 2 001"));
    assert!(at("D 1 wide") < at("D 2 000") && at(&format!("D 2 {:03}", WIDE - 1)) < at("D 1 z"));
}

#[test]
fn a_walk_can_be_stopped_and_a_missing_share_fails() {
    let temp = Temp::new();
    temp.file("s/a/one.txt", "1");
    let share = share(&temp, "s");
    let progress = Progress::default();
    progress.stop.store(true, Ordering::Relaxed);
    assert_eq!(build(&share, &temp.0.join("1.idx"), 4, &progress).unwrap_err(), "stopped");
    let missing = Share { name: "none".into(), root: temp.0.join("none") };
    assert!(build(&missing, &temp.0.join("2.idx"), 4, &Progress::default()).unwrap_err().starts_with("cannot list"));
}

#[test]
fn an_index_still_being_written_is_searched_as_far_as_it_goes() {
    let temp = Temp::new();
    let index = temp.0.join("s.idx.new");
    let mut writer = Writer::create(&index, "s").unwrap();
    writer.folder(0, 1, "s").unwrap();
    writer.file(10, 1_700_000_000, "報告書.docx").unwrap();
    writer.out.flush().unwrap();
    let found = scan(&index, &words("報告書"), 10).unwrap();
    assert_eq!((found.total, found.complete), (1, false));
    assert_eq!(found.hits[0].modified, 1_700_000_000);
    writer.finish().unwrap();
    assert!(scan(&index, &words("報告書"), 10).unwrap().complete);
    assert!(scan(&temp.0.join("none.idx"), &words("x"), 10).is_none());
    // Not an index at all.
    assert!(scan(&temp.file("plain.txt", "hello"), &words("x"), 10).is_none());
}

#[test]
fn names_are_folded_for_comparing() {
    assert_eq!(fold("ＱＲＧＷ設計書.PDF"), "qrgw設計書.pdf");
    assert_eq!(fold("ｶﾞｲﾄﾞ"), "ガイド");
    assert_eq!(fold("Read Me.TXT"), "read me.txt");
}
