//! The uploaded files: a cache by content so each file is uploaded once, and the holder chats
//! that keep them alive on Tachyon (listed in a file, so a killed app's holders can be deleted).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};

use super::source::load;
use super::{sha256_hex, Attachment, Loaded, Source};
use crate::tachyon::{TabList, TachyonClient, TachyonError};

struct Entry {
    attachment: Attachment,
    holder: Option<String>, // tab id of the chat that keeps the file alive
}

#[derive(Default)]
struct Cache {
    by_hash: HashMap<String, Entry>,
    /// Every holder chat ever kept, even if its cache entry was dropped since; deleted at cleanup.
    holder_tabs: HashSet<String>,
    /// Raised by cleanup: what was being uploaded then belongs to the account or workspace
    /// that was left, and is not remembered.
    generation: u64,
}

pub struct AttachmentStore {
    cache: Mutex<Cache>,
    resolving: tokio::sync::Mutex<()>,
    /// The holder chats' tabs, so a killed app's holders can be deleted later.
    holder_list: TabList,
    http: reqwest::Client,
}

impl AttachmentStore {
    pub fn new(holders_file: Option<PathBuf>) -> Self {
        Self {
            cache: Mutex::new(Cache::default()),
            resolving: tokio::sync::Mutex::new(()),
            holder_list: TabList::new(holders_file, TabList::HOLDERS),
            http: crate::net::client().connect_timeout(Duration::from_secs(30)).build().expect("HTTP client"),
        }
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().expect("attachment cache lock")
    }

    /// Upload what isn't cached yet; one Attachment or error message per source.
    pub async fn resolve(
        &self,
        tachyon: &TachyonClient,
        sources: &[Source],
        cwd: Option<&str>,
    ) -> Result<Vec<Result<Attachment, String>>, TachyonError> {
        // Read (or downloaded) before the lock is taken: a slow address must not hold up the
        // other requests' files.
        let mut loaded: Vec<Result<(String, Loaded), String>> = Vec::new();
        for source in sources {
            let file = load(source, cwd, &self.http).await;
            loaded.push(file.map(|file| (sha256_hex(&[file.mime.as_bytes(), b"\0", &file.data]), file)));
        }
        let _resolving = self.resolving.lock().await;
        let digests: HashSet<&String> = loaded.iter().flatten().map(|(digest, _)| digest).collect();
        self.forget_vanished(tachyon, &digests).await?;

        // What each file was uploaded as: from the cache, or uploaded now. The cache is not
        // looked at again: a logout or another workspace may empty it meanwhile (cleanup).
        let (mut attached, generation): (HashMap<&String, Attachment>, u64) = {
            let cache = self.cache();
            let known = digests.iter().filter_map(|digest| Some((*digest, cache.by_hash.get(*digest)?.attachment.clone())));
            (known.collect(), cache.generation)
        };
        let mut failed: HashMap<&String, String> = HashMap::new();
        let mut uploaded: Vec<&String> = Vec::new();
        for (digest, file) in loaded.iter().flatten() {
            if attached.contains_key(digest) || failed.contains_key(digest) {
                continue;
            }
            match tachyon.upload_file(file.data.clone(), &file.mime).await {
                Ok(file_id) => {
                    attached.insert(digest, Attachment { file_id, name: file.name.clone(), mime: file.mime.clone() });
                    uploaded.push(digest);
                }
                Err(e) => {
                    failed.insert(digest, format!("upload of {} failed: {e}", file.name));
                }
            }
        }
        if !uploaded.is_empty() {
            let new = || uploaded.iter().map(|digest| &attached[*digest]);
            let files: Vec<Value> = new().map(|a| json!({"fileId": a.file_id, "fileName": a.name, "mimeType": a.mime})).collect();
            tachyon.persist_files(&Value::Array(files)).await?;
            let names: Vec<&str> = new().map(|a| a.name.as_str()).collect();
            log::info!("uploaded {} file(s) to Tachyon: {}", uploaded.len(), names.join(", "));
            let mut cache = self.cache();
            if cache.generation == generation {
                for digest in &uploaded {
                    cache.by_hash.insert((*digest).clone(), Entry { attachment: attached[*digest].clone(), holder: None });
                }
            }
        }

        Ok(loaded
            .iter()
            .map(|item| match item {
                Err(e) => Err(e.clone()),
                Ok((digest, file)) => match (failed.get(digest), attached.get(digest)) {
                    (Some(e), _) => Err(e.clone()),
                    (None, Some(attachment)) => Ok(attachment.clone()),
                    (None, None) => Err(format!("{} was not uploaded", file.name)), // every file is one or the other
                },
            })
            .collect())
    }

    /// Drop cache entries whose file no longer exists (e.g. holder chat deleted in the web UI).
    /// Those no chat holds yet are asked about too: the chat a file was uploaded for may have
    /// ended before it became the holder (the client went away), and the file went with it.
    async fn forget_vanished(&self, tachyon: &TachyonClient, digests: &HashSet<&String>) -> Result<(), TachyonError> {
        let held: Vec<(String, String)> = {
            let cache = self.cache();
            digests
                .iter()
                .filter_map(|d| cache.by_hash.get(*d).map(|e| ((*d).clone(), e.attachment.file_id.clone())))
                .collect()
        };
        if held.is_empty() {
            return Ok(());
        }
        let ids: Vec<String> = held.iter().map(|(_, id)| id.clone()).collect();
        let alive = tachyon.existing_file_ids(&ids).await?;
        let mut cache = self.cache();
        for (digest, file_id) in held {
            if !alive.contains(&file_id)
                && let Some(entry) = cache.by_hash.remove(&digest)
            {
                log::info!("cached file {} is gone from Tachyon; uploading again", entry.attachment.name);
            }
        }
        Ok(())
    }

    /// Make tab_id the holder of any attachment that has none; true if the tab must be kept.
    pub fn claim(&self, tab_id: &str, attachments: &[Attachment]) -> bool {
        let mut cache = self.cache();
        let mut claimed = false;
        for entry in cache.by_hash.values_mut() {
            if entry.holder.is_none() && attachments.iter().any(|a| a.file_id == entry.attachment.file_id) {
                entry.holder = Some(tab_id.into());
                claimed = true;
            }
        }
        if claimed {
            cache.holder_tabs.insert(tab_id.into());
            self.holder_list.write(&sorted(&cache.holder_tabs));
        }
        claimed
    }

    pub fn holders(&self) -> Vec<String> {
        sorted(&self.cache().holder_tabs)
    }

    pub async fn cleanup(&self, tachyon: &TachyonClient) {
        let tabs = self.holders();
        for tab_id in &tabs {
            tachyon.delete_tab(tab_id).await;
        }
        {
            let mut cache = self.cache();
            cache.by_hash.clear();
            cache.holder_tabs.clear();
            cache.generation += 1;
            self.holder_list.write(&sorted(&cache.holder_tabs));
        }
        if !tabs.is_empty() {
            log::info!("deleted {} Tachyon chat(s) that held attachments", tabs.len());
        }
    }

    /// Holder chats of an app run that was killed before it could clean up (those of this run
    /// stay: they hold the files in the cache).
    pub async fn delete_leftovers(&self, tachyon: &TachyonClient) {
        if self.holder_list.delete_leftovers(tachyon, || self.holders()).await > 0 {
            let cache = self.cache();
            self.holder_list.write(&sorted(&cache.holder_tabs));
        }
    }
}

fn sorted(tabs: &HashSet<String>) -> Vec<String> {
    let mut tabs: Vec<String> = tabs.iter().cloned().collect();
    tabs.sort();
    tabs
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::tachyon::read_tab_ids as load_holders;
    use crate::testing::{temp_dir, FakeTachyon};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake";

    #[tokio::test]
    async fn store_dedupes_reuses_and_reuploads_vanished() {
        let fake = FakeTachyon::start().await;
        let tachyon = fake.client();
        let dir = temp_dir("store");
        let holders = dir.join("holders.json");
        let store = AttachmentStore::new(Some(holders.clone()));
        let src = Source::Inline { name: "a.png".into(), mime: "image/png".into(), data: PNG.into() };

        let first = store.resolve(&tachyon, &[src.clone(), src.clone()], None).await.unwrap();
        let ids: Vec<String> = first.iter().map(|a| a.clone().unwrap().file_id).collect();
        assert_eq!(ids, ["file1", "file1"]);
        assert_eq!(fake.state().uploads.len(), 1);
        assert_eq!(fake.state().persisted, [json!({"fileId": "file1", "fileName": "a.png", "mimeType": "image/png"})]);

        let first: Vec<Attachment> = first.into_iter().map(Result::unwrap).collect();
        assert!(store.claim("tabA", &first));
        assert!(!store.claim("tabB", &first)); // already held
        assert_eq!(load_holders(&holders), ["tabA"]);

        let again = store.resolve(&tachyon, std::slice::from_ref(&src), None).await.unwrap();
        assert_eq!(again[0].as_ref().unwrap().file_id, "file1");
        assert_eq!(fake.state().uploads.len(), 1);

        fake.state().alive = Some(HashSet::new()); // holder chat deleted elsewhere: the file is gone
        let third = store.resolve(&tachyon, &[src], None).await.unwrap();
        assert_eq!(third[0].as_ref().unwrap().file_id, "file2");

        let missing = Source::path(dir.join("nope.pdf").to_str().unwrap());
        let bad = store.resolve(&tachyon, &[missing], None).await.unwrap();
        assert!(bad[0].as_ref().unwrap_err().contains("not found"));

        // A killed run's holders are deleted (after a login); this run's hold the cached files.
        std::fs::write(&holders, r#"["tabA", "tabOld"]"#).unwrap();
        store.delete_leftovers(&tachyon).await;
        assert_eq!(fake.state().deleted, ["tabOld"]);
        assert_eq!(load_holders(&holders), ["tabA"]);

        store.cleanup(&tachyon).await;
        assert_eq!(fake.state().deleted, ["tabOld", "tabA"]);
        assert!(load_holders(&holders).is_empty());
    }

    #[tokio::test]
    async fn a_file_whose_chat_ended_before_it_held_it_is_uploaded_again() {
        let fake = FakeTachyon::start().await;
        let tachyon = fake.client();
        let store = AttachmentStore::new(None);
        let src = Source::Inline { name: "a.png".into(), mime: "image/png".into(), data: PNG.into() };
        let first = store.resolve(&tachyon, std::slice::from_ref(&src), None).await.unwrap();
        assert_eq!(first[0].as_ref().unwrap().file_id, "file1");
        // No chat claimed it (the client went away before the reply began), and it is gone.
        fake.state().alive = Some(HashSet::new());
        let again = store.resolve(&tachyon, &[src], None).await.unwrap();
        assert_eq!(again[0].as_ref().unwrap().file_id, "file2");
    }
}
