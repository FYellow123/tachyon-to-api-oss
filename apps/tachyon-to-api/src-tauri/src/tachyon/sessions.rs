//! Tachyon chats ("agent sessions" in tabs): one per request, taken from a pool of chats
//! created ahead, and deleted again; the pool file lets the next start delete a killed run's.
//! Every chat is created in the app's section of the chat list (section.rs).

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use reqwest::Method;
use serde_json::{json, Value};

use super::section::tab_body;
use super::{TabList, TachyonClient, TachyonError};

const SESSION_TITLE: &str = "Tachyon API proxy";

/// Pre-created sessions older than this are discarded, not used.
const POOL_MAX_AGE: Duration = Duration::from_secs(600);

pub(super) struct Pool {
    /// (tab id, agent session id, created): creating one takes two requests (1-2 s), which
    /// would otherwise delay every turn.
    ready: VecDeque<(String, String, Instant)>,
    filling: usize,
    max_age: Duration,
    /// The tabs of `ready`, so that a killed app's can be deleted (tabs.rs).
    list: TabList,
}

impl Pool {
    pub(super) fn new(list: TabList) -> Self {
        Pool { ready: VecDeque::new(), filling: 0, max_age: POOL_MAX_AGE, list }
    }

    fn tabs(&self) -> Vec<String> {
        self.ready.iter().map(|(tab, _, _)| tab.clone()).collect()
    }

    /// List the chats that are ready now. Called with the pool locked, after every change.
    pub(super) fn save(&self) {
        self.list.write(self.ready.iter().map(|(tab, _, _)| tab));
    }
}

impl TachyonClient {
    pub(super) fn pool(&self) -> std::sync::MutexGuard<'_, Pool> {
        self.inner.pool.lock().expect("pool lock")
    }

    /// Delete the pre-created chats now.
    pub(super) async fn delete_pool(&self) {
        let pooled: Vec<String> = self.pool().ready.drain(..).map(|(tab, _, _)| tab).collect();
        for tab_id in &pooled {
            self.delete_tab(tab_id).await;
        }
        // A client that had none (e.g. a check while the proxy runs) leaves the list alone.
        if !pooled.is_empty() {
            self.pool().save();
        }
    }

    /// The chats created ahead were in the section that is gone, and gone with it: none of
    /// them is handed to a request (deleting them is in case one is there after all).
    fn discard_pool(&self) {
        let pooled: Vec<String> = {
            let mut pool = self.pool();
            let pooled: Vec<String> = pool.ready.drain(..).map(|(tab, _, _)| tab).collect();
            if !pooled.is_empty() {
                pool.save();
            }
            pooled
        };
        for tab_id in pooled {
            self.delete_tab_later(tab_id);
        }
        self.fill_pool();
    }

    /// (tab id, agent session id), from the pool when one is ready (unless fresh).
    /// Deleting the tab removes the chat from history.
    pub async fn create_session(&self, fresh: bool) -> Result<(String, String), TachyonError> {
        if fresh {
            return self.new_session().await;
        }
        let mut session = None;
        let mut stale = Vec::new();
        {
            let mut pool = self.pool();
            let had_pool = !pool.ready.is_empty();
            while session.is_none() {
                let Some((tab_id, session_id, created)) = pool.ready.pop_front() else { break };
                if created.elapsed() < pool.max_age {
                    session = Some((tab_id, session_id));
                } else {
                    stale.push(tab_id);
                }
            }
            if had_pool {
                pool.save();
            }
        }
        for tab_id in stale {
            self.delete_tab_later(tab_id);
        }
        self.fill_pool();
        match session {
            Some(session) => Ok(session),
            None => self.new_session().await,
        }
    }

    /// Top the pool up to [tachyon] session_pool in the background.
    pub fn fill_pool(&self) {
        if self.inner.closed.load(Ordering::SeqCst) || self.is_signed_out() {
            return;
        }
        let mut pool = self.pool();
        while pool.ready.len() + pool.filling < self.inner.settings.session_pool {
            pool.filling += 1;
            let client = self.clone();
            self.inner.tasks.spawn(async move { client.add_to_pool().await });
        }
    }

    async fn add_to_pool(&self) {
        let created = self.new_session().await;
        if let Ok((tab_id, _)) = &created
            && (self.inner.closed.load(Ordering::SeqCst) || self.is_signed_out())
        {
            self.pool().filling -= 1;
            self.delete_tab(tab_id).await; // closed or logged out meanwhile
            return;
        }
        let mut pool = self.pool();
        pool.filling -= 1;
        match created {
            Ok((tab_id, session_id)) => {
                pool.ready.push_back((tab_id, session_id, Instant::now()));
                pool.save();
            }
            // The pool is an optimisation.
            Err(e) => log::warn!("could not pre-create a Tachyon chat: {e}"),
        }
    }

    async fn new_session(&self) -> Result<(String, String), TachyonError> {
        let tab = self.new_tab().await?;
        let tab_id = id_of(&tab)?;
        let session = self
            .call_json(Method::POST, &self.ws("/agent-sessions"), Some(&json!({"agentSessionTabId": tab_id})))
            .await
            .and_then(|session| id_of(&session));
        match session {
            Ok(session_id) => Ok((tab_id, session_id)),
            Err(e) => {
                self.delete_tab_later(tab_id); // no file lists it: nothing else would delete it
                Err(e)
            }
        }
    }

    /// A chat's tab, in the app's section (section.rs): no chat is created outside it. A
    /// section that is gone is made anew, once.
    async fn new_tab(&self) -> Result<Value, TachyonError> {
        let url = self.ws("/agent-session-tabs");
        let mut section = self.section().await?;
        let mut created = self.call_json(Method::POST, &url, Some(&tab_body(SESSION_TITLE, section.as_deref()))).await;
        if let (Err(e), Some(gone)) = (&created, &section)
            && e.status == 404
        {
            if self.forget_section(gone).await {
                self.discard_pool();
            }
            section = self.section().await?;
            created = self.call_json(Method::POST, &url, Some(&tab_body(SESSION_TITLE, section.as_deref()))).await;
        }
        created
    }

    pub async fn delete_tab(&self, tab_id: &str) {
        let url = self.ws(&format!("/agent-session-tabs/{tab_id}"));
        if let Err(e) = self.call(Method::DELETE, &url, None).await {
            // Cleanup must never break a response.
            log::warn!("failed to delete Tachyon chat {tab_id}: {e}");
        }
    }

    pub fn delete_tab_later(&self, tab_id: String) {
        let client = self.clone();
        self.inner.tasks.spawn(async move { client.delete_tab(&tab_id).await });
    }

    /// Pre-created chats of an earlier run that was killed before it could clean up (those of
    /// this run stay).
    pub async fn delete_leftover_pool(&self) {
        let list = self.pool().list.clone();
        list.delete_leftovers(self, || self.pool().tabs()).await;
        self.pool().save();
    }

    #[cfg(test)]
    fn load_pool(&self) -> Vec<String> {
        self.pool().list.read()
    }
}

pub(super) fn id_of(record: &Value) -> Result<String, TachyonError> {
    record["id"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| TachyonError::of(502, crate::problem::Problem::new("tachyon.no_id").because(format!("{:.200}", record.to_string()))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tachyon::test_support::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Arc, Mutex};
    use wiremock::ResponseTemplate;

    #[tokio::test]
    async fn session_pool_serves_precreated_chats_and_cleans_up() {
        let created = Arc::new(AtomicUsize::new(0));
        let deleted = Arc::new(Mutex::new(Vec::new()));
        let (c, d) = (created.clone(), deleted.clone());
        let server = server(move |request| {
            let path = request.url.path();
            if request.method == Method::DELETE {
                d.lock().unwrap().push(path.rsplit('/').next().unwrap().to_string());
                return ResponseTemplate::new(204);
            }
            if path.ends_with("/agent-session-tabs") {
                let n = c.fetch_add(1, Ordering::SeqCst) + 1;
                return ResponseTemplate::new(201).set_body_json(json!({"id": format!("tab{n}")}));
            }
            let n = c.load(Ordering::SeqCst);
            ResponseTemplate::new(201).set_body_json(json!({"id": format!("session{n}")}))
        })
        .await;
        let pool_file = std::env::temp_dir().join(format!("tachyon-pool-test-{}.json", std::process::id()));
        let (mut client, _) = client_for(&server.uri(), "sid=old", Some(pool_file.clone()));
        Arc::get_mut(&mut client.inner).unwrap().settings.session_pool = 1;

        async fn settle(client: &TachyonClient) {
            while client.pool().filling > 0 || !client.inner.tasks.is_empty() {
                tokio::task::yield_now().await;
            }
        }

        client.fill_pool();
        settle(&client).await; // pool filled before the first request
        assert_eq!(client.load_pool(), ["tab1"]);
        let first = client.create_session(false).await.unwrap();
        assert_eq!(first.0, "tab1"); // served from the pool, no wait
        assert_eq!(created.load(Ordering::SeqCst), 1);
        settle(&client).await; // refilled in the background
        assert_eq!(created.load(Ordering::SeqCst), 2);
        assert_eq!(client.load_pool(), ["tab2"]);

        client.pool().max_age = Duration::ZERO; // too old: discarded, not used
        let second = client.create_session(false).await.unwrap();
        assert!(second.0 != "tab1" && second.0 != "tab2", "{second:?}");
        client.close().await;
        assert!(deleted.lock().unwrap().contains(&"tab2".to_string()));
        assert!(client.load_pool().is_empty());
    }
}
