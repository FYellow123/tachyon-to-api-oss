use super::index::tests::{share, Temp};
use super::*;
use std::time::Instant;

#[test]
fn ids_and_addresses_are_understood() {
    let parsed = |id: &str| parse_id(id, "fileserver");
    assert_eq!(parsed("smb:10.全社共有/規程/就業規則.pdf").as_deref(), Some("10.全社共有/規程/就業規則.pdf"));
    assert_eq!(parsed(r" \\FILESERVER\10.全社共有\規程\ ").as_deref(), Some("10.全社共有/規程"));
    assert_eq!(parsed("smb://fileserver.corp.example/d_share/a b.txt").as_deref(), Some("d_share/a b.txt"));
    assert_eq!(parsed("//fileserver/d_share").as_deref(), Some("d_share"));
    assert_eq!(parsed("SMB:").as_deref(), Some(""));
    assert_eq!(parsed(r"\\fileserver").as_deref(), Some(""));
    assert_eq!(parsed(r"\\other\d_share\a.txt"), None);
    assert_eq!(parsed("jira:ABC-1"), None);
    assert_eq!(parsed("https://fileserver/x"), None);
}

#[tokio::test]
async fn the_index_is_built_searched_and_refreshed() {
    let temp = Temp::new();
    temp.file("共有/規程/就業規則_2026.pdf", "%PDF-");
    temp.file("共有/規程/旅費規程.docx", "x");
    temp.file("案件/QRGW/見積書.txt", "合計 100 円\n");
    let dir = temp.0.join("index");
    let files = FileServer::with_shares(Some(dir.clone()), "srv", vec![share(&temp, "共有"), share(&temp, "案件")]);
    assert!(files.due(Duration::from_secs(3600)));
    assert_eq!(files.overview().indexed_at, None);
    assert!(files.search("規程", 10).await.unwrap_err().contains("not built yet"));

    let refreshed = files.refresh().await.unwrap();
    assert_eq!((refreshed.totals, refreshed.failed.len()), (Totals { folders: 4, files: 3 }, 0));
    assert!(!files.due(Duration::from_secs(3600)) && files.due(Duration::ZERO));
    let overview = files.overview();
    assert_eq!((overview.shares, overview.files, overview.entries, overview.indexing), (2, 3, 7, false));
    assert!(overview.indexed_at.is_some());

    let found = files.search("共有 規程", 10).await.unwrap();
    assert!(found.starts_with("## File server \\\\srv (folder and file names) — 2 match(es)\n"), "{found}");
    assert!(found.contains(". [folder] 規程 · ") &&found.contains("   id: smb:共有/規程\n"), "{found}");
    assert!(found.contains("   id: smb:共有/規程/旅費規程.docx\n") && found.contains("Names only, as of 20"), "{found}");
    assert!(files.search("ｑｒｇｗ 見積", 1).await.unwrap().contains("id: smb:案件/QRGW/見積書.txt"));
    assert!(files.search("  ", 10).await.is_err());

    // The indexes outlive the app, and a share that is gone loses its index.
    let again = FileServer::with_shares(Some(dir.clone()), "srv", vec![share(&temp, "案件")]);
    assert!(!again.due(Duration::from_secs(3600)));
    assert!(again.search("見積書", 10).await.unwrap().contains("1 match(es)"));
    assert!(index_path(&dir, "共有").exists());
    again.refresh().await.unwrap();
    assert!(!index_path(&dir, "共有").exists() && index_path(&dir, "案件").exists());
    // Another server: everything is indexed anew.
    let other = FileServer::with_shares(Some(dir.clone()), "other", vec![share(&temp, "案件")]);
    assert!(other.due(Duration::from_secs(3600)));
    assert_eq!(other.overview().files, 0);

    let unreachable = FileServer::with_shares(Some(dir), "srv", Vec::new());
    assert!(unreachable.search("見積書", 10).await.unwrap_err().contains("cannot be reached"));
    assert!(unreachable.refresh().await.is_none());
}

/// Against the real file server, to measure: `TTA_SMB_SERVER=fileserver TTA_SMB_DIR=<empty folder>
/// cargo test --release real_server -- --ignored --nocapture`. Walks every share the user can
/// read (TTA_SMB_SHARES=50.,40.: only those whose names start so; TTA_SMB_THREADS: listing
/// threads per share), which takes a while; prints numbers only, no names.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "walks the real file server"]
async fn real_server_is_indexed_and_searched() {
    let (Ok(server), Ok(dir)) = (std::env::var("TTA_SMB_SERVER"), std::env::var("TTA_SMB_DIR")) else {
        panic!("set TTA_SMB_SERVER and TTA_SMB_DIR");
    };
    let dir = PathBuf::from(dir);
    let files = FileServer::new(Some(dir.clone()));
    println!("shares: {:?}", files.check(&server).await.map_err(|e| e.to_string()));
    if let Ok(only) = std::env::var("TTA_SMB_SHARES") {
        files.state().shares.retain(|share| only.split(',').any(|start| share.name.starts_with(start)));
        println!("walking {} of them", files.state().shares.len());
    }
    let size = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum::<u64>();
    let refreshed = files.refresh().await.unwrap();
    println!(
        "walk with {} threads a share: {} files, {} folders, {} failed, {} s, index {:.1} MB",
        listing_threads(),
        refreshed.totals.files,
        refreshed.totals.folders,
        refreshed.failed.len(),
        refreshed.seconds,
        size(&dir) as f64 / 1_048_576.0
    );
    refreshed.failed.iter().for_each(|failure| println!("  failed: {} chars", failure.len()));
    for query in std::env::var("TTA_SMB_QUERIES").unwrap_or_else(|_| "議事録|設計書 2026|pdf".into()).split('|') {
        let started = Instant::now();
        let found = files.search(query, 10).await.unwrap();
        let head = found.lines().next().unwrap_or_default();
        println!("search {query:?}: {} in {} ms", head.rsplit('—').next().unwrap_or_default().trim(), started.elapsed().as_millis());
    }
}

#[tokio::test]
async fn folders_are_listed_and_files_read_as_they_are_now() {
    let temp = Temp::new();
    temp.file("案件/QRGW/見積書.txt", "合計 100 円\n");
    temp.file("案件/QRGW/図/構成.png", "\0\0");
    let files = FileServer::with_shares(None, "srv", vec![share(&temp, "案件")]);
    let (shares, keep) = files.read("").await.unwrap();
    assert_eq!((shares.as_str(), keep), ("# \\\\srv — 1 share(s)\n\n- [folder] smb:案件\n", false));

    let (folder, keep) = files.read("案件/QRGW").await.unwrap();
    assert!(folder.starts_with("# \\\\srv\\案件\\QRGW — 1 folder(s), 1 file(s)\n\n- [folder] smb:案件/QRGW/図\n- smb:案件/QRGW/見積書.txt, 1 KB · "), "{folder}");
    assert!(!keep);
    let (file, keep) = files.read("案件/QRGW/見積書.txt").await.unwrap();
    assert!(file.starts_with("# 見積書.txt\nPath: \\\\srv\\案件\\QRGW\\見積書.txt, 1 KB · modified ") && file.ends_with("\n\n合計 100 円\n"), "{file}");
    assert!(keep);

    assert!(files.read("案件/QRGW/none.txt").await.unwrap_err().contains("was not found"));
    assert!(files.read("案件/../secret").await.unwrap_err().contains("not a path"));
    assert!(files.read("C:/Windows").await.unwrap_err().contains("not a path"));
    assert!(files.read("人事/x").await.unwrap_err().contains("there are 案件"));
    assert!(files.read("案件/QRGW/図/構成.png").await.is_err()); // nothing to read as text
}
