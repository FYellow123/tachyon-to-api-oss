//! Which app of the two runs. Both serve the company search at the same address, with the same
//! settings and registrations, so only one of them runs at a time (the user's choice, 2026-12-25).
//! Tachyon to API has the search in it and takes over from Knowledge MCP, which leaves; when
//! Knowledge MCP is started while Tachyon to API runs, it shows that one and leaves.
//!
//! Each holds a lock from its start to its very end (`only_one`); the system frees it however the
//! app ends. The one that listens says so in a file beside the shared settings. The file can be left over from an app
//! that was killed: what counts is that the app answers at the address in it.

use std::fs::{File, TryLockError};
use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const TACHYON: &str = "tachyon-to-api";
pub const KNOWLEDGE: &str = "knowledge-mcp";
/// The file, in the folder of the shared settings (config.rs).
pub const FILE: &str = "running.json";

/// The file that is locked, beside it.
pub const LOCK: &str = "running.lock";

/// For an answer from an app on this computer. Nothing listening there takes Windows two seconds
/// to find out by itself.
const ANSWER_WITHIN: Duration = Duration::from_secs(1);
/// For the other app to quit: it ends its calls and gives its files free. Or to start: until it
/// answers.
pub const QUIT_WITHIN: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Running {
    pub app: String,
    pub url: String,
}

fn read(file: &Path) -> Option<Running> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

/// `app` listens at `url` now.
pub fn note(file: &Path, app: &str, url: &str) {
    let running = Running { app: app.into(), url: url.into() };
    if let Err(e) = crate::atomic::write(file, &serde_json::to_vec(&running).expect("it serializes")) {
        log::warn!("cannot note in {} where the app listens: {e}", file.display());
    }
}

/// `app` quits: nothing is left to be said, unless the other one says it by now.
pub fn forget(file: &Path, app: &str) {
    if read(file).is_some_and(|running| running.app == app) {
        let _ = std::fs::remove_file(file);
    }
}

fn http() -> Option<reqwest::Client> {
    crate::net::builder().no_proxy().timeout(ANSWER_WITHIN).build().ok()
}

/// `app`, if it runs.
pub async fn find(file: &Path, app: &str) -> Option<Running> {
    let running = read(file).filter(|running| running.app == app)?;
    let answer = http()?.get(format!("{}/ping", running.url)).send().await.ok()?;
    let answer: Value = answer.json().await.ok()?;
    (answer["app"] == running.app).then_some(running)
}

/// Ask a running app to do something ("show", "quit"); whether it will. `key`: the API key both
/// apps ask for.
pub async fn ask(running: &Running, what: &str, key: &str) -> bool {
    let Some(http) = http() else { return false };
    let asked = http.post(format!("{}/{what}", running.url)).header("x-api-key", key).send().await;
    asked.is_ok_and(|answer| answer.status().is_success())
}

/// What an app holds while it runs. Without a file the lock could not be made: the app runs
/// without it.
pub struct OnlyOne(#[allow(dead_code)] Option<File>);

/// Be the one of the two apps that runs: from before its files are read until the process ends.
/// None: the other one starts, runs or quits.
pub fn only_one(lock: &Path) -> Option<OnlyOne> {
    if let Some(folder) = lock.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let file = match File::options().create(true).truncate(false).write(true).open(lock) {
        Ok(file) => file,
        Err(e) => {
            log::warn!("cannot open {}: {e}", lock.display());
            return Some(OnlyOne(None));
        }
    };
    match file.try_lock() {
        Ok(()) => Some(OnlyOne(Some(file))),
        Err(TryLockError::WouldBlock) => None,
        Err(TryLockError::Error(e)) => {
            log::warn!("cannot lock {}: {e}", lock.display());
            Some(OnlyOne(None))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    /// Knowledge MCP does not run.
    NotNeeded,
    /// It ran and has quit.
    Over,
    /// It runs and does not quit: the search is its own as long as it does.
    Refused,
}

/// Have Knowledge MCP leave, and be the one that runs. Also when it is only starting: it is
/// asked as soon as it answers. `lock`, `file`: LOCK and FILE.
pub async fn take_over(lock: &Path, file: &Path, key: &str) -> (Taken, Option<OnlyOne>) {
    let asked = Instant::now();
    let mut result = Taken::NotNeeded;
    loop {
        match ask_to_quit(file, key).await {
            Taken::Refused => return (Taken::Refused, None),
            Taken::Over => result = Taken::Over,
            Taken::NotNeeded => {}
        }
        if let Some(only) = only_one(lock) {
            return (result, Some(only));
        }
        if asked.elapsed() > QUIT_WITHIN {
            log::warn!("the other app has the lock and neither answers nor ends");
            return (Taken::Refused, None);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Have Knowledge MCP quit if it runs, and wait until it has.
async fn ask_to_quit(file: &Path, key: &str) -> Taken {
    let Some(running) = find(file, KNOWLEDGE).await else { return Taken::NotNeeded };
    if !ask(&running, "quit", key).await {
        log::warn!("Knowledge MCP runs at {} and does not quit when asked", running.url);
        return Taken::Refused;
    }
    // It takes the file away as the last thing it does.
    let asked = Instant::now();
    while read(file).is_some_and(|now| now == running) {
        if asked.elapsed() > QUIT_WITHIN {
            log::warn!("Knowledge MCP was asked to quit and still runs");
            return Taken::Refused;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Taken::Over
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn only_an_app_that_answers_runs() {
        let dir = crate::testing::temp_dir("running");
        let file = dir.join(FILE);
        assert_eq!(find(&file, KNOWLEDGE).await, None); // no file
        note(&file, KNOWLEDGE, "http://127.0.0.1:9"); // left over from one that was killed
        assert_eq!(find(&file, KNOWLEDGE).await, None);

        let server = MockServer::start().await;
        let ping = ResponseTemplate::new(200).set_body_json(serde_json::json!({"app": KNOWLEDGE}));
        Mock::given(method("GET")).and(path("/ping")).respond_with(ping).mount(&server).await;
        note(&file, KNOWLEDGE, &server.uri());
        assert!(find(&file, KNOWLEDGE).await.is_some());
        assert_eq!(find(&file, TACHYON).await, None);
        // Another program has the port now.
        note(&file, TACHYON, &server.uri());
        assert_eq!(find(&file, TACHYON).await, None);

        forget(&file, KNOWLEDGE); // not its own word
        assert!(file.exists());
        forget(&file, TACHYON);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn one_app_runs_at_a_time() {
        let dir = crate::testing::temp_dir("only-one");
        let lock = dir.join("new folder").join(LOCK);
        let first = only_one(&lock).unwrap();
        assert!(first.0.is_some());
        assert!(only_one(&lock).is_none());
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            drop(first);
        });
        let (taken, only) = take_over(&lock, &dir.join(FILE), "").await; // waited for it to end
        assert_eq!((taken, only.is_some()), (Taken::NotNeeded, true));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn asking_to_quit_waits_until_the_other_app_has_quit() {
        let dir = crate::testing::temp_dir("take-over");
        let file = dir.join(FILE);
        assert_eq!(ask_to_quit(&file, "k").await, Taken::NotNeeded);
        let server = MockServer::start().await;
        let ping = ResponseTemplate::new(200).set_body_json(serde_json::json!({"app": KNOWLEDGE}));
        Mock::given(method("GET")).and(path("/ping")).respond_with(ping).mount(&server).await;
        Mock::given(method("POST")).and(path("/quit")).and(header("x-api-key", "k")).respond_with(ResponseTemplate::new(200)).mount(&server).await;
        note(&file, KNOWLEDGE, &server.uri());
        assert_eq!(ask_to_quit(&file, "wrong").await, Taken::Refused);
        assert!(file.exists());

        let quits = file.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            forget(&quits, KNOWLEDGE);
        });
        let started = Instant::now();
        assert_eq!(ask_to_quit(&file, "k").await, Taken::Over);
        assert!(started.elapsed() >= Duration::from_millis(250));
        let _ = std::fs::remove_dir_all(dir);
    }
}
