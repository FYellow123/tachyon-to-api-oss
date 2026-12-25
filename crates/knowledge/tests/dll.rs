//! The library as the apps use it: the DLL, loaded and called through its C functions.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app_shared::knowledge::protocol::{Ask, Command, Event, Host, Reply, Settings, Setup, Tell};
use app_shared::knowledge::remote::Remote;
use app_shared::knowledge::Knowledge;
use app_shared::problem::Problem;
use app_shared::requests::State;
use serde_json::{json, Value};

#[derive(Default)]
struct Heard(Mutex<Vec<Event>>);

impl Host for Heard {
    fn event(&self, event: Event) {
        self.0.lock().unwrap().push(event);
    }

    fn ask(&self, ask: Ask) -> Result<Value, Problem> {
        match ask {
            Ask::Save { .. } => Err(Problem::new("settings.save").because("the disk is full")),
            _ => Ok(Value::Null),
        }
    }
}

/// Beside the test's program, or one folder up.
fn dll() -> PathBuf {
    let name = format!("{}knowledge_library{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    let folder = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    [folder.join(&name), folder.join("..").join(&name)].into_iter().find(|path| path.exists()).expect("the DLL is built with the tests")
}

fn mcp(message: Value) -> Command {
    Command::Mcp { user_agent: "claude-code/2.1.0 (cli)".into(), body: message.to_string() }
}

/// One test: a process has one library.
#[tokio::test]
async fn the_dll_answers_reports_and_gives_up() {
    let heard = Arc::new(Heard::default());
    // Takes connections and never answers: a call that waits.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut knowledge = Knowledge::default();
    knowledge.smb.enabled = false;
    knowledge.jira.url = format!("http://{}/jira", silent.local_addr().unwrap());
    knowledge.jira.token = "t".into();
    let settings = Settings { knowledge, login_seconds: 5.0, dumps: false };
    let setup = Setup { name: "Test App".into(), version: "9.8.7".into(), settings, ..Setup::default() };
    let library = Remote::start(&dll(), &setup, heard.clone()).unwrap();

    let reply: Reply = library.command(&mcp(json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}))).await.unwrap();
    let info = &reply.body.unwrap()["result"]["serverInfo"];
    assert_eq!((reply.status, &info["title"], &info["version"]), (200, &json!("Test App"), &json!("9.8.7")));

    // What the app cannot do comes back as its problem, in one piece.
    let refused = library.command::<Value>(&Command::SetTeams { enabled: true }).await.unwrap_err();
    assert_eq!(refused.to_string(), Problem::new("settings.save").because("the disk is full").to_string());

    // A client that hangs up: the call ends in the library too, as disconnected.
    let read = mcp(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "read", "arguments": {"id": "jira:ABC-1"}}}));
    let waited = tokio::time::timeout(Duration::from_millis(500), library.command::<Reply>(&read)).await;
    assert!(waited.is_err(), "{waited:?}");
    let ended = |event: &Event| matches!(event, Event::Record { record } if record.state == State::Disconnected && record.client == "claude_code");
    let started = Instant::now();
    while !heard.0.lock().unwrap().iter().any(ended) {
        assert!(started.elapsed() < Duration::from_secs(5), "the call goes on");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // Its log arrives, with where a line comes from.
    let logged = |event: &Event| matches!(event, Event::Log { target, text, .. } if target.starts_with("knowledge_library") && text.starts_with("MCP read: jira:ABC-1"));
    assert!(heard.0.lock().unwrap().iter().any(logged));

    library.tell(&Tell::Quit);
    library.stop();
    let after = tokio::time::timeout(Duration::from_secs(1), library.command::<Value>(&Command::Check)).await;
    assert!(after.is_err(), "nothing is answered any more");
}
