//! The request log the window shows: one record per /v1/messages request and per call of the MCP
//! tools, appended to a file per day (`<dir>/YYYY-MM-DD.jsonl`) once it ends and kept for 7 days.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

/// Days of request logs kept.
pub const KEEP_DAYS: i64 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    Done,
    Error,
    Disconnected,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Failure {
    /// The HTTP status answered; 0 for an MCP call (its error is answered as text, to the model).
    pub status: u16,
    /// What the client (or, for an MCP call, the model) was answered: English.
    pub message: String,
    /// What went wrong, for the window (None: an MCP call, whose answer is the model's, and the
    /// records from before 2026-12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<crate::problem::Problem>,
}

/// See RequestRecord in src/api.ts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub started: String,
    pub client: String,
    pub user_agent: String,
    pub client_model: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub stream: bool,
    pub thinking: bool,
    pub tools: usize,
    pub files: usize,
    pub prompt_chars: usize,
    /// How the request's Tachyon chat came about (server/sessions.rs, Origin): "continued" and
    /// "resumed" went on in the chat kept for the conversation, the others started a new one.
    #[serde(default)]
    pub chat: Option<String>,
    /// The characters actually sent to Tachyon: all of the prompt in a new chat, only what is
    /// new in a kept one (plus the bridge's own notes).
    #[serde(default)]
    pub sent_chars: usize,
    pub state: State,
    pub duration_ms: Option<u64>,
    pub stop_reason: Option<String>,
    pub tool_calls: usize,
    pub bridge_rounds: usize,
    pub output_chars: usize,
    pub thinking_chars: usize,
    pub web_sources: usize,
    pub error: Option<Failure>,
    pub dumped: bool,
    /// Set for a call of the MCP tools (server/mcp.rs) instead of a /v1/messages request: its
    /// answer's characters are in output_chars; the Tachyon fields stay empty.
    #[serde(default)]
    pub mcp: Option<McpCall>,
}

/// One call of the MCP tools: what the client asked, and the company's systems it talked to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpCall {
    /// "search" or "read".
    pub tool: String,
    /// The arguments as the client sent them (query, sources, cql, jql, limit / id, offset).
    pub arguments: serde_json::Value,
    /// The systems talked to, in the order they finished.
    pub systems: Vec<SystemCall>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SystemCall {
    /// knowledge::Source::id: "confluence", "jira", "bitbucket", "backlog", "sharepoint", "smb" or "teams".
    pub system: String,
    /// Ended with an error, or given up.
    pub failed: bool,
}

impl Record {
    pub fn new(id: &str, user_agent: &str, client_model: &str, stream: bool) -> Self {
        Self {
            id: id.into(),
            started: chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, false),
            client: client_of(user_agent).into(),
            user_agent: user_agent.into(),
            client_model: client_model.into(),
            model: None,
            effort: None,
            stream,
            thinking: false,
            tools: 0,
            files: 0,
            prompt_chars: 0,
            chat: None,
            sent_chars: 0,
            state: State::Running,
            duration_ms: None,
            stop_reason: None,
            tool_calls: 0,
            bridge_rounds: 0,
            output_chars: 0,
            thinking_chars: 0,
            web_sources: 0,
            error: None,
            dumped: false,
            mcp: None,
        }
    }

    /// A call of the MCP tool `tool` (no model, nothing streamed).
    pub fn mcp(id: &str, user_agent: &str, tool: &str, arguments: serde_json::Value) -> Self {
        let mut record = Self::new(id, user_agent, "", false);
        record.mcp = Some(McpCall { tool: tool.into(), arguments, systems: Vec::new() });
        record
    }

    /// "2026-10-30" of `started`.
    pub fn day(&self) -> &str {
        self.started.get(..10).unwrap_or_default()
    }
}

/// Which client sent a request, from its User-Agent ("claude-cli/2.1 (external, cli)",
/// "codex_cli_rs/0.179.0 ...", "opencode/1.2 ai-sdk/anthropic ...").
pub fn client_of(user_agent: &str) -> &'static str {
    let ua = user_agent.to_ascii_lowercase();
    if ua.contains("claude-cli") || ua.contains("claude-code") {
        "claude_code"
    } else if ua.contains("codex") {
        "codex" // "codex_cli_rs/0.179.0 …", "codex_vscode/…", "Codex Desktop/…"
    } else if ua.contains("opencode") {
        "opencode"
    } else {
        "other"
    }
}

pub type Observer = Arc<dyn Fn(&Record) + Send + Sync>;

/// One request's record while it runs: every change goes to the observer; the first final
/// state (done, error, ...) wins, later ones are ignored.
#[derive(Clone)]
pub struct Track {
    record: Arc<Mutex<Record>>,
    started: Instant,
    observer: Option<Observer>,
}

impl std::fmt::Debug for Track {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Track").field(&self.id()).finish()
    }
}

impl Track {
    pub fn new(record: Record, observer: Option<Observer>) -> Self {
        let track = Self { record: Arc::new(Mutex::new(record)), started: Instant::now(), observer };
        track.publish();
        track
    }

    /// A track nobody watches (tests).
    #[cfg(any(test, feature = "testing"))]
    pub fn detached(id: &str) -> Self {
        Self::new(Record::new(id, "", "", false), None)
    }

    pub fn id(&self) -> String {
        self.lock().id.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Record> {
        self.record.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn publish(&self) {
        let record = self.lock().clone();
        if let Some(observer) = &self.observer {
            observer(&record);
        }
    }

    /// Change a running request (ignored once it ended).
    pub fn update(&self, change: impl FnOnce(&mut Record)) {
        {
            let mut record = self.lock();
            if record.state != State::Running {
                return;
            }
            change(&mut record);
        }
        self.publish();
    }

    /// End the request (only the first call counts).
    pub fn finish(&self, state: State, change: impl FnOnce(&mut Record)) {
        {
            let mut record = self.lock();
            if record.state != State::Running {
                return;
            }
            change(&mut record);
            record.state = state;
            record.duration_ms = Some(self.started.elapsed().as_millis() as u64);
        }
        self.publish();
    }

    pub fn fail(&self, failure: impl Into<Failure>) {
        let failure = failure.into();
        self.finish(State::Error, |r| r.error = Some(failure));
    }

    #[cfg(any(test, feature = "testing"))]
    pub fn snapshot(&self) -> Record {
        self.lock().clone()
    }
}

/// The log: requests still running in memory, ended ones in the day files.
pub struct RequestLog {
    dir: PathBuf,
    running: Mutex<HashMap<String, Record>>,
}

impl RequestLog {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, running: Mutex::new(HashMap::new()) }
    }

    /// Take in a record's new state.
    pub fn observe(&self, record: &Record) {
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        if record.state == State::Running {
            running.insert(record.id.clone(), record.clone());
            return;
        }
        running.remove(&record.id);
        drop(running);
        if let Err(e) = self.append(record) {
            log::warn!("could not save the request log in {}: {e}", self.dir.display());
        }
    }

    fn append(&self, record: &Record) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(self.file(record.day()))?;
        let line = serde_json::to_string(record).expect("a record serializes") + "\n";
        file.write_all(line.as_bytes())
    }

    fn file(&self, day: &str) -> PathBuf {
        self.dir.join(format!("{day}.jsonl"))
    }

    /// Days with requests, newest first.
    pub fn days(&self) -> Vec<String> {
        let mut days: Vec<String> = day_files(&self.dir).into_iter().map(|(day, _)| day).collect();
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        for record in running.values() {
            if !days.iter().any(|d| d == record.day()) {
                days.push(record.day().to_string());
            }
        }
        days.sort_by(|a, b| b.cmp(a));
        days
    }

    /// A day's requests, newest first, the running ones included.
    pub fn day(&self, day: &str) -> Vec<Record> {
        let mut records: Vec<Record> = match std::fs::read_to_string(self.file(day)) {
            Ok(text) => text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect(),
            Err(_) => Vec::new(),
        };
        let running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        records.extend(running.values().filter(|r| r.day() == day).cloned());
        records.sort_by(|a, b| b.started.cmp(&a.started));
        records
    }

    /// Delete day files older than KEEP_DAYS; returns how many.
    pub fn prune(&self) -> usize {
        let today = chrono::Local::now().date_naive();
        day_files(&self.dir)
            .into_iter()
            .filter(|(day, _)| {
                chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
                    .is_ok_and(|d| (today - d).num_days() >= KEEP_DAYS)
            })
            .filter(|(_, path)| std::fs::remove_file(path).is_ok())
            .count()
    }
}

/// (day, path) of the day files in `dir`.
fn day_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let day = name.strip_suffix(".jsonl")?;
            chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
            Some((day.to_string(), entry.path()))
        })
        .collect()
}

/// How long a request's dump is kept.
pub const DUMP_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

/// Delete old debug dumps; returns how many were deleted.
pub fn prune_dumps(dir: &Path, max_age: Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let now = SystemTime::now();
    entries
        .flatten()
        .filter(|entry| {
            let modified = entry.metadata().and_then(|m| m.modified());
            modified.is_ok_and(|m| now.duration_since(m).unwrap_or_default() > max_age)
        })
        .filter(|entry| std::fs::remove_file(entry.path()).is_ok())
        .count()
}

/// Write one part ("prompt", "output") of a request's dump into `dir`; whether it was written.
pub fn write_dump(dir: &Path, id: &str, name: &str, text: &str) -> bool {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let path = dir.join(format!("{stamp}_{id}_{name}.txt"));
    match std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, text)) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("could not write {}: {e}", path.display());
            false
        }
    }
}

/// The prompt and output debug mode kept for a request (see Proxy::dump).
pub fn find_dumps(dir: &Path, id: &str) -> (Option<String>, Option<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return (None, None) };
    let (mut prompt, mut output) = (None, None);
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(&format!("_{id}_prompt.txt")) {
            prompt = std::fs::read_to_string(entry.path()).ok();
        } else if name.ends_with(&format!("_{id}_output.txt")) {
            output = std::fs::read_to_string(entry.path()).ok();
        }
    }
    (prompt, output)
}

#[cfg(test)]
mod tests;
