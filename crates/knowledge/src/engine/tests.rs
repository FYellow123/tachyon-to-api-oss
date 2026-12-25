use app_shared::knowledge::protocol::{Folders, WindowState};
use app_shared::knowledge::{Knowledge, Service};
use app_shared::testing::temp_dir;

use super::*;

/// An app that keeps what it hears.
#[derive(Default)]
struct Fake {
    heard: Mutex<Vec<Event>>,
    asked: Mutex<Vec<Ask>>,
    /// The settings file.
    settings: Mutex<Knowledge>,
    engine: Mutex<Option<Arc<Engine>>>,
}

impl Host for Fake {
    fn event(&self, event: Event) {
        lock(&self.heard).push(event);
    }

    fn ask(&self, ask: Ask) -> Result<Value, Problem> {
        lock(&self.asked).push(ask.clone());
        let answer = match ask {
            Ask::Save { base, new } => {
                let mut settings = lock(&self.settings);
                let saved = if *settings == *base {
                    *settings = *new;
                    let engine = lock(&self.engine).clone().unwrap();
                    let told = Settings { knowledge: settings.clone(), login_seconds: 5.0, dumps: false };
                    engine.tell(Tell::Settings { settings: Box::new(told) });
                    Saved::Done
                } else {
                    Saved::Stale { settings: Box::new(settings.clone()) }
                };
                serde_json::to_value(saved)
            }
            Ask::Register { remove } => {
                // As the apps do it: called back while the library waits.
                let engine = lock(&self.engine).clone().unwrap();
                engine.register(Some("http://127.0.0.1:8787"), None, &remove);
                Ok(Value::Null)
            }
            Ask::OpenWindow { .. } => Ok(7.into()),
            Ask::Go { .. } => Ok(Value::Null),
            Ask::Window { .. } => serde_json::to_value(WindowState { closed: true, ..WindowState::default() }),
        };
        answer.map_err(Problem::error)
    }
}

impl Fake {
    fn notes(&self) -> Vec<String> {
        let notes = |event: &Event| match event {
            Event::Note { key, .. } => Some(key.clone()),
            _ => None,
        };
        lock(&self.heard).iter().filter_map(notes).collect()
    }

    /// The newest status sent.
    fn status(&self) -> KnowledgeStatus {
        let statuses = |event: &Event| match event {
            Event::Status { seq, status } => Some((*seq, status.clone())),
            _ => None,
        };
        *lock(&self.heard).iter().filter_map(statuses).max_by_key(|(seq, _)| *seq).unwrap().1
    }
}

fn start(name: &str, knowledge: Knowledge, installed: &[McpClient]) -> (Arc<Fake>, Arc<Engine>, std::path::PathBuf) {
    let dir = temp_dir(name);
    let registry = McpRegistry::new(dir.join(".claude.json"), dir.join("settings.json"), dir.join("config.toml"), dir.join("opencode"), dir.join("kiro.json"));
    let fake = Arc::new(Fake { settings: Mutex::new(knowledge.clone()), ..Fake::default() });
    let library = Library::new(knowledge.clone(), Folders::default());
    let settings = Settings { knowledge, login_seconds: 5.0, dumps: false };
    let engine = Engine::with(library, Some(registry), settings, installed.to_vec(), fake.clone());
    *lock(&fake.engine) = Some(engine.clone());
    (fake, engine, dir)
}

/// The file server is not asked in tests.
fn no_file_server() -> Knowledge {
    let mut knowledge = Knowledge::default();
    knowledge.smb.enabled = false;
    knowledge
}

#[tokio::test]
async fn the_switches_register_the_installed_clients_and_take_them_out() {
    let (fake, engine, dir) = start("engine-switches", no_file_server(), &[McpClient::ClaudeCode, McpClient::Kiro]);
    engine.command(Command::SetMcp { enabled: true }).await.unwrap();
    assert!(lock(&fake.settings).mcp);
    let status = fake.status();
    assert!(status.mcp && status.kiro && status.revision == 1);
    assert_eq!(status.registered, [McpClient::ClaudeCode, McpClient::Kiro]);
    assert!(dir.join(".claude.json").exists() && dir.join("kiro.json").exists() && !dir.join("config.toml").exists());

    engine.command(Command::SetMcpClient { client: McpClient::Kiro, enabled: false }).await.unwrap();
    assert_eq!(fake.status().registered, [McpClient::ClaudeCode]);
    assert!(!std::fs::read_to_string(dir.join("kiro.json")).unwrap().contains("tachyon-to-api"));
    engine.command(Command::SetMcpClient { client: McpClient::Codex, enabled: true }).await.unwrap(); // not installed

    engine.command(Command::SetMcp { enabled: false }).await.unwrap();
    assert!(fake.status().registered.is_empty() && !fake.status().mcp);
    assert!(!std::fs::read_to_string(dir.join(".claude.json")).unwrap().contains("tachyon-to-api"));
    assert_eq!(fake.notes(), ["mcp_on", "mcp_client_off", "mcp_off"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_change_is_made_to_the_settings_as_they_are_now() {
    let (fake, engine, dir) = start("engine-stale", no_file_server(), &[]);
    // Saved in the settings page, and the library was not told yet.
    lock(&fake.settings).jira.token = "typed".into();
    engine.command(Command::SetTeams { enabled: true }).await.unwrap();
    let settings = lock(&fake.settings).clone();
    assert!(settings.teams.enabled && settings.jira.token == "typed");
    assert_eq!(*engine.cfg(), settings);
    assert_eq!(lock(&fake.asked).iter().filter(|ask| matches!(ask, Ask::Save { .. })).count(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_login_window_the_user_closes_leaves_everything_as_it_was() {
    let mut knowledge = no_file_server();
    knowledge.confluence = crate::test_support::service("http://127.0.0.1:9/wiki", "kept");
    let (fake, engine, dir) = start("engine-login", knowledge.clone(), &[]);
    let services = vec![Service::Confluence.into(), Linked::SharePoint];
    engine.command(Command::Connect { services }).await.unwrap();
    assert_eq!(*lock(&fake.settings), knowledge);
    assert_eq!(fake.status().confluence.state, LinkState::None); // as before: never checked
    let closed = |event: &Event| matches!(event, Event::CloseWindow { window: 7 });
    assert_eq!(lock(&fake.heard).iter().filter(|event| closed(event)).count(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn nothing_is_begun_while_the_app_quits() {
    let (fake, engine, dir) = start("engine-quit", no_file_server(), &[]);
    engine.tell(Tell::Quit);
    let refused = engine.command(Command::SetMcp { enabled: true }).await.unwrap_err();
    assert_eq!(refused, Problem::new("app.quitting"));
    assert!(lock(&fake.asked).is_empty());
    let _ = std::fs::remove_dir_all(dir);
}
