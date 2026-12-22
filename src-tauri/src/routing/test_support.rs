//! Shared by the routing tests: a scratch directory with a router, sample configs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

use super::files::{loads, write};
use super::{client_key, proxy_url, Client, Router, Target};

pub(super) const CLAUDE_ORIGINAL: &str = "{\r\n  \"model\": \"opus\",\r\n  \"env\": {\r\n    \"NO_PROXY\": \"localhost\"\r\n  }\r\n}\r\n";
pub(super) const OPENCODE_ORIGINAL: &str = "{\n  // my config\n  \"$schema\": \"https://opencode.ai/config.json\",\n}\n";

/// A scratch directory with a router whose clients live inside it.
pub(super) struct Scratch {
    pub(super) dir: PathBuf,
    pub(super) router: Router,
}

impl Scratch {
    pub(super) fn new() -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("tachyon-routing-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let router = Router::new(dir.join("state.json"), dir.join("claude"), dir.join("codex"), dir.join("opencode"));
        Self { dir, router }
    }

    pub(super) fn claude(&self) -> PathBuf {
        self.router.config_path(Client::ClaudeCode)
    }

    pub(super) fn codex(&self) -> PathBuf {
        self.router.config_path(Client::Codex)
    }

    pub(super) fn opencode(&self) -> PathBuf {
        self.router.config_path(Client::Opencode)
    }

    pub(super) fn state_exists(&self) -> bool {
        self.dir.join("state.json").exists()
    }

    pub(super) fn apply_all(&self, target: &Target) {
        for client in Client::ALL {
            self.router.apply(client, target).unwrap();
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub(super) fn put(path: &Path, text: &str) {
    write(path, text).unwrap();
}

pub(super) fn read_json(path: &Path) -> Value {
    Value::Object(loads(&std::fs::read_to_string(path).unwrap()).unwrap())
}

pub(super) fn target(models: &[&str]) -> Target {
    Target {
        url: proxy_url("127.0.0.1", 8787),
        key: client_key(""),
        api_key: String::new(),
        default_model: "latest:CLAUDE_OPUS".into(),
        default_effort: "HIGH".into(),
        models: models.iter().map(|m| m.to_string()).collect(),
        info: HashMap::new(),
        language: "en",
        proxy: Default::default(),
        claude: Default::default(),
        codex: Default::default(),
    }
}
