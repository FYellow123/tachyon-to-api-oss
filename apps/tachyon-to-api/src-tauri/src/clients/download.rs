//! Downloads into a file, SHA-256 hashed on the way, with progress.

use crate::net::ThroughProxy;
use std::path::Path;

use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use super::Report;
use crate::problem::Problem;

/// A file downloaded: its SHA-256 (lowercase hex) and size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Saved {
    pub sha256: String,
    pub bytes: u64,
}

/// GET `url`; an HTTP error status is an error.
pub(super) async fn get(http: &reqwest::Client, url: &str) -> Result<reqwest::Response, Problem> {
    let response = http.get(url).send_through_proxy().await.map_err(|e| Problem::new("download.reach").arg("url", url).because_chain(&e))?;
    if !response.status().is_success() {
        return Err(Problem::new("download.status").arg("url", url).arg("status", response.status()));
    }
    Ok(response)
}

pub(super) async fn text(http: &reqwest::Client, url: &str) -> Result<String, Problem> {
    get(http, url).await?.text().await.map_err(|e| Problem::new("download.read").arg("url", url).because_chain(&e))
}

/// Save the body of `response` to `dest`; `size` is the size expected (else Content-Length is
/// shown as the total). A body of another size than `size` is an error.
pub(super) async fn save(response: reqwest::Response, dest: &Path, size: Option<u64>, report: &dyn Report) -> Result<Saved, Problem> {
    let url = response.url().to_string();
    let total = size.or(response.content_length());
    let mut file = tokio::fs::File::create(dest).await.map_err(|e| Problem::new("file.create").arg("path", dest.display()).because(e))?;
    let mut hasher = Sha256::new();
    let mut bytes = 0u64;
    let mut stream = response.bytes_stream();
    report.received(0, total);
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| Problem::new("download.broke").arg("url", &url).because_chain(&e))?;
        hasher.update(&chunk);
        file.write_all(&chunk).await.map_err(|e| Problem::new("file.write").arg("path", dest.display()).because(e))?;
        bytes += chunk.len() as u64;
        report.received(bytes, total);
    }
    file.flush().await.map_err(|e| Problem::new("file.write").arg("path", dest.display()).because(e))?;
    if let Some(size) = size
        && size != bytes
    {
        return Err(Problem::new("download.size").arg("url", &url).arg("bytes", bytes).arg("size", size));
    }
    Ok(Saved { sha256: hex(&hasher.finalize()), bytes })
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A SHA-256 written as 64 hex digits (any case).
pub(super) fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.chars().all(|c| c.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[derive(Default)]
    struct Seen(Mutex<Vec<(u64, Option<u64>)>>);

    impl Report for Seen {
        fn received(&self, received: u64, total: Option<u64>) {
            self.0.lock().unwrap().push((received, total));
        }
        fn installing(&self) {}
    }

    #[tokio::test]
    async fn saves_hashes_and_reports() {
        let server = MockServer::start().await;
        Mock::given(method("GET")).and(path("/f")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"abc".to_vec())).mount(&server).await;
        let http = crate::net::builder().no_proxy().build().unwrap();
        let dir = std::env::temp_dir().join(format!("tta-download-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let seen = Seen::default();
        let response = get(&http, &format!("{}/f", server.uri())).await.unwrap();
        let saved = save(response, &dir.join("f"), Some(3), &seen).await.unwrap();
        assert_eq!(saved.sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(std::fs::read(dir.join("f")).unwrap(), b"abc");
        {
            let seen = seen.0.lock().unwrap();
            assert_eq!(seen.first(), Some(&(0, Some(3))));
            assert_eq!(seen.last(), Some(&(3, Some(3))));
        }

        let response = get(&http, &format!("{}/f", server.uri())).await.unwrap();
        assert!(save(response, &dir.join("g"), Some(4), &Seen::default()).await.unwrap_err().to_string().contains("4 expected"));
        assert!(get(&http, &format!("{}/missing", server.uri())).await.unwrap_err().to_string().contains("404"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sha256_text() {
        assert!(is_sha256(&"a".repeat(64)));
        assert!(!is_sha256(&"g".repeat(64)));
        assert!(!is_sha256("abc"));
    }
}
