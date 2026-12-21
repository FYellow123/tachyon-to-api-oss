//! Tachyon's model list (/models), cached for MODELS_TTL, and the chat model ids taken from it.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use reqwest::Method;
use serde_json::Value;

use super::{TachyonClient, TachyonError, MODELS_TTL};

impl TachyonClient {
    /// The /models list (shared, not copied: it is read for every request).
    pub async fn models(&self, refresh: bool) -> Result<Arc<Vec<Value>>, TachyonError> {
        self.fetch_models(refresh, true).await
    }

    async fn fetch_models(&self, refresh: bool, login: bool) -> Result<Arc<Vec<Value>>, TachyonError> {
        if !refresh
            && let Some((models, at)) = &*self.inner.models.lock().expect("models lock")
            && at.elapsed() < MODELS_TTL
        {
            return Ok(models.clone());
        }
        let models = match self.call_json_with(Method::GET, &self.ws("/models"), None, login).await? {
            Value::Array(models) => Arc::new(models),
            _ => Arc::default(),
        };
        *self.inner.models.lock().expect("models lock") = Some((models.clone(), Instant::now()));
        Ok(models)
    }

    pub async fn chat_model_ids(&self) -> Vec<String> {
        chat_ids(self.models(false).await)
    }

    /// The chat model ids without ever logging in, for the routing: it runs under a lock, and a
    /// login may wait minutes for the user in its window. Without a session: the last list
    /// fetched (however old), else the built-in one; the routed clients get the real list once
    /// logged in (app/account.rs).
    pub async fn chat_model_ids_without_login(&self) -> Vec<String> {
        let fetched = self.fetch_models(false, false).await;
        let last = || self.inner.models.lock().expect("models lock").as_ref().map(|(models, _)| models.clone());
        chat_ids(fetched.or_else(|e| last().ok_or(e)))
    }

    /// Whether Tachyon charges nothing for the model, by the last fetched list (false when it
    /// does not say).
    pub fn is_free(&self, model: &str) -> bool {
        let models = self.inner.models.lock().expect("models lock");
        models.iter().flat_map(|(list, _)| list.iter()).any(|m| m["aiServiceType"] == model && m["isFree"] == true)
    }

    /// The last fetched /models records by id (empty if none was fetched yet).
    pub fn model_details(&self) -> HashMap<String, Value> {
        let models = self.inner.models.lock().expect("models lock");
        models
            .iter()
            .flat_map(|(list, _)| list.iter())
            .filter_map(|m| Some((m["aiServiceType"].as_str()?.to_string(), m.clone())))
            .collect()
    }
}

fn chat_ids(models: Result<Arc<Vec<Value>>, TachyonError>) -> Vec<String> {
    match models {
        Ok(models) => models
            .iter()
            .filter(|m| m["isAvailableForChat"].as_bool().unwrap_or(false))
            .filter_map(|m| m["aiServiceType"].as_str().map(str::to_string))
            .collect(),
        Err(e) => {
            log::warn!("could not fetch model list ({e}); using built-in list");
            crate::catalog::FALLBACK_CHAT_MODELS.iter().map(|s| s.to_string()).collect()
        }
    }
}
