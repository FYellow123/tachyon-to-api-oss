//! Files for read_media: upload to Tachyon's blob storage, persist, and look up which still exist.

use crate::net::ThroughProxy;
use std::collections::HashSet;

use bytes::Bytes;
use reqwest::header::CONTENT_TYPE;
use reqwest::Method;
use serde_json::{json, Value};

use super::{TachyonClient, TachyonError};

impl TachyonClient {
    /// Upload bytes to Tachyon's temporary blob storage; returns the file id (call
    /// persist_files before attaching it).
    pub async fn upload_file(&self, data: Bytes, mime_type: &str) -> Result<String, TachyonError> {
        for attempt in 0..2 {
            let info = self.call_json(Method::POST, &self.ws("/agent-session-files/upload-url"), None).await?;
            let (Some(upload_url), Some(file_id)) = (info["uploadUrl"].as_str(), info["fileId"].as_str()) else {
                return Err(TachyonError::of(502, crate::problem::Problem::new("tachyon.no_upload_url")));
            };
            let put = self
                .inner
                .http
                .put(upload_url)
                .header("x-ms-blob-type", "BlockBlob")
                .header("x-ms-blob-content-type", mime_type)
                .header(CONTENT_TYPE, mime_type)
                .body(data.clone())
                .send_through_proxy()
                .await
                // Without the address: the upload URL carries its signature.
                .map_err(|e| TachyonError::of(502, crate::problem::Problem::new("tachyon.upload").because_chain(&e.without_url())))?;
            let status = put.status().as_u16();
            if matches!(status, 200 | 201 | 409) {
                return Ok(file_id.to_string());
            }
            // 403 = the upload URL expired; get a new one.
            if status != 403 || attempt == 1 {
                return Err(TachyonError::of(502, crate::problem::Problem::new("tachyon.upload_status").arg("status", status)));
            }
        }
        unreachable!("the loop returns on its second attempt")
    }

    /// files: [{"fileId", "fileName", "mimeType"}]
    pub async fn persist_files(&self, files: &Value) -> Result<(), TachyonError> {
        self.call(Method::POST, &self.ws("/agent-session-files/persist"), Some(&json!({"files": files})))
            .await
            .map(drop)
    }

    pub async fn existing_file_ids(&self, file_ids: &[String]) -> Result<HashSet<String>, TachyonError> {
        if file_ids.is_empty() {
            return Ok(HashSet::new());
        }
        let query: Vec<(&str, &str)> = file_ids.iter().map(|id| ("ids", id.as_str())).collect();
        let url = reqwest::Url::parse_with_params(&self.ws("/files"), &query)
            .map_err(|e| TachyonError::of(500, crate::problem::Problem::new("tachyon.file_query").because(e)))?;
        let data = self.call_json(Method::GET, url.as_str(), None).await?;
        Ok(data["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f["fileId"].as_str().map(str::to_string))
            .collect())
    }
}
