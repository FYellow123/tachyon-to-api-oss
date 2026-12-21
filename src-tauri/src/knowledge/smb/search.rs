//! Searching the index for folders and files whose path has every word of the query.

use super::index::{self, fold, Hit};
use super::{index_path, local, new_path, FileServer};
use crate::knowledge::read::size_text;
use crate::knowledge::search::showing;

/// Words of a query that are looked for.
const MAX_WORDS: usize = 12;

impl FileServer {
    /// The folders and files whose path has every word of `query`, as a section of the search's
    /// answer.
    pub async fn search(&self, query: &str, limit: usize) -> Result<String, String> {
        let mut words: Vec<String> = Vec::new();
        for word in fold(query).split_whitespace() {
            if words.len() < MAX_WORDS && !words.iter().any(|w| w == word) {
                words.push(word.to_string());
            }
        }
        if words.is_empty() {
            return Err("it needs a query".into());
        }
        // `oldest`: of the indexes of this server's shares; `current`: the indexes kept are this
        // server's (after the settings named another, they are the old one's until the refresh).
        let (server, shares, oldest, current) = {
            let state = self.state();
            (state.server.clone(), state.shares.clone(), state.indexed().iter().map(|i| i.at).min(), state.kept_is_current())
        };
        if shares.is_empty() {
            return Err("the file server cannot be reached now (it answers inside the company network only)".into());
        }
        let scans = shares.iter().map(|share| {
            // The index being written, while there is none yet (the first walk takes a while).
            let candidates = self.dir.as_ref().map(|dir| {
                let kept = current.then(|| index_path(dir, &share.name));
                kept.into_iter().chain([new_path(dir, &share.name)]).collect::<Vec<_>>()
            });
            let words = words.clone();
            tokio::task::spawn_blocking(move || candidates?.iter().find(|path| path.exists()).and_then(|path| index::scan(path, &words, limit)))
        });
        let mut hits: Vec<Hit> = Vec::new();
        let (mut total, mut entries, mut indexed, mut complete) = (0, 0, 0, true);
        for found in futures_util::future::join_all(scans).await {
            match found {
                Ok(Some(found)) => {
                    total += found.total;
                    entries += found.entries.folders + found.entries.files;
                    indexed += 1;
                    complete &= found.complete;
                    hits.extend(found.hits);
                }
                _ => complete = false,
            }
        }
        if indexed == 0 {
            return Err(format!(
                r"the index of \\{server} is not built yet (the first time takes a while after the app starts); browse it with read and the id smb: meanwhile"
            ));
        }
        index::sort(&mut hits);
        hits.truncate(limit);
        let mut text = format!("## File server \\\\{server} (folder and file names) — {total} match(es){}\n", showing(total, hits.len()));
        for (i, hit) in hits.iter().enumerate() {
            let name = hit.path.rsplit('/').next().unwrap_or(&hit.path);
            match hit.size {
                Some(size) => text.push_str(&format!("{}. {name}{} · {}\n", i + 1, size_text(size), local(hit.modified, "%Y-%m-%d"))),
                None => text.push_str(&format!("{}. [folder] {name} · {}\n", i + 1, local(hit.modified, "%Y-%m-%d"))),
            }
            text.push_str(&format!("   id: smb:{}\n", hit.path));
        }
        if complete {
            let oldest = oldest.unwrap_or(0);
            text.push_str(&format!(
                "(Names only, as of {}: the text inside the files is not searched. Every word must be in the path, one of them in the name itself. Read a folder's id to list what is in it now.)\n",
                local(oldest, "%Y-%m-%d %H:%M")
            ));
        } else {
            text.push_str(&format!(
                "(The index is still being built, {entries} names so far: more may match. Read a folder's id to list what is in it now.)\n"
            ));
        }
        Ok(text)
    }
}
