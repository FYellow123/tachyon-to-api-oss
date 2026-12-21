use super::*;
use crate::tachyon::test_support::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use wiremock::{MockServer, Request, ResponseTemplate};

/// A fake Tachyon with sections: what it holds, and the requests that changed it.
#[derive(Default)]
struct Fake {
    /// Section id -> (name, the tabs in it).
    sections: BTreeMap<String, (String, Vec<String>)>,
    made: usize,
    /// Tabs created in no section.
    loose: Vec<String>,
    log: Vec<String>,
    /// Creating a section fails with this status.
    refuse_sections: Option<u16>,
}

impl Fake {
    fn add(&mut self, name: &str, tabs: &[&str]) -> String {
        self.made += 1;
        let id = format!("section{}", self.made);
        self.sections.insert(id.clone(), (name.into(), tabs.iter().map(|t| t.to_string()).collect()));
        id
    }

    fn names(&self) -> Vec<&str> {
        self.sections.values().map(|(name, _)| name.as_str()).collect()
    }
}

fn respond(fake: &Mutex<Fake>, request: &Request) -> ResponseTemplate {
    let mut fake = fake.lock().unwrap();
    let path = request.url.path().strip_prefix("/api/v2/workspaces/ws").unwrap().to_string();
    let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
    let missing = || ResponseTemplate::new(404).set_body_json(json!({"detail": "AgentSessionTabDirectory not found"}));
    match (request.method.as_str(), path.as_str()) {
        ("GET", SECTIONS) => {
            let list: Vec<Value> = fake
                .sections
                .iter()
                .map(|(id, (name, tabs))| {
                    let tabs: Vec<Value> = tabs.iter().map(|t| json!({"id": t})).collect();
                    json!({"id": id, "name": name, "agentSessionTabs": tabs})
                })
                .collect();
            ResponseTemplate::new(200).set_body_json(json!({"directories": list}))
        }
        ("POST", SECTIONS) => {
            if let Some(status) = fake.refuse_sections {
                return ResponseTemplate::new(status).set_body_json(json!({"detail": "no sections today"}));
            }
            let name = body["name"].as_str().unwrap().to_string();
            let id = fake.add(&name, &[]);
            fake.log.push(format!("create {name}"));
            ResponseTemplate::new(201).set_body_json(json!({"id": id, "name": name, "agentSessionTabs": []}))
        }
        ("DELETE", section) if section.starts_with(SECTIONS) => {
            let id = section.rsplit('/').next().unwrap();
            match fake.sections.remove(id) {
                Some((name, tabs)) => {
                    fake.log.push(format!("delete {name} with {} chat(s)", tabs.len()));
                    ResponseTemplate::new(204)
                }
                None => missing(),
            }
        }
        ("POST", "/agent-session-tabs") => {
            let tab = format!("tab{}", fake.log.len());
            match body.get("agentSessionTabDirectoryId").and_then(Value::as_str) {
                None => fake.loose.push(tab.clone()),
                Some(id) => match fake.sections.get_mut(id) {
                    Some((_, tabs)) => tabs.push(tab.clone()),
                    None => return missing(),
                },
            }
            fake.log.push(format!("chat {tab}"));
            ResponseTemplate::new(201).set_body_json(json!({"id": tab}))
        }
        ("POST", "/agent-sessions") => ResponseTemplate::new(201).set_body_json(json!({"id": "session"})),
        ("DELETE", tab) if tab.starts_with("/agent-session-tabs/") => {
            let id = tab.rsplit('/').next().unwrap();
            for (_, tabs) in fake.sections.values_mut() {
                tabs.retain(|t| t != id);
            }
            ResponseTemplate::new(204)
        }
        other => panic!("unexpected request: {other:?}"),
    }
}

async fn start() -> (MockServer, Arc<Mutex<Fake>>) {
    let fake = Arc::new(Mutex::new(Fake::default()));
    let shared = fake.clone();
    (server(move |request| respond(&shared, request)).await, fake)
}

fn section_file(name: &str) -> PathBuf {
    crate::testing::temp_dir(name).join("chat-section.json")
}

/// A client whose chats go into the section `name`, remembered in `file`.
fn client(server: &MockServer, name: &str, file: &std::path::Path) -> TachyonClient {
    client_with_pool(server, name, file, None)
}

/// The same, with chats made ahead and listed in `pool_file`.
fn client_with_pool(server: &MockServer, name: &str, file: &std::path::Path, pool_file: Option<PathBuf>) -> TachyonClient {
    let (mut client, _) = client_for(&server.uri(), "sid=old", pool_file);
    let settings = &mut Arc::get_mut(&mut client.inner).unwrap().settings;
    settings.section = name.into();
    settings.section_file = Some(file.to_path_buf());
    client
}

#[tokio::test]
async fn every_chat_is_created_in_the_apps_section() {
    let (server, fake) = start().await;
    fake.lock().unwrap().add("New section", &[]); // the user's own: left alone
    let file = section_file("created");
    let app = client(&server, "Tachyon to API", &file);

    // Three chats at once (as the chats created ahead are): one section for all.
    let (a, b, c) = tokio::join!(app.create_session(false), app.create_session(false), app.create_session(true));
    let chats = [a.unwrap().0, b.unwrap().0, c.unwrap().0];
    {
        let fake = fake.lock().unwrap();
        assert_eq!(fake.names(), ["New section", "Tachyon to API"]);
        assert!(fake.loose.is_empty(), "{:?}", fake.loose);
        let mut held = fake.sections["section2"].1.clone();
        held.sort();
        let mut created = chats.to_vec();
        created.sort();
        assert_eq!(held, created);
    }

    // The next run (and the settings page's new client) knows the section by its id, also
    // after it was renamed on Tachyon's page.
    fake.lock().unwrap().sections.get_mut("section2").unwrap().0 = "Renamed on the page".into();
    let next = client(&server, "Tachyon to API", &file);
    next.create_session(true).await.unwrap();
    let fake = fake.lock().unwrap();
    assert_eq!(fake.names(), ["New section", "Renamed on the page"]);
    assert_eq!(fake.sections["section2"].1.len(), 4);
}

#[tokio::test]
async fn a_section_of_that_name_is_shared_and_another_name_is_another_section() {
    let (server, fake) = start().await;
    let shared = fake.lock().unwrap().add("Tachyon to API", &["another computer's chat"]);
    let file = section_file("shared");

    // Another computer made the section: this one's chats join it.
    let app = client(&server, "Tachyon to API", &file);
    app.create_session(true).await.unwrap();
    assert_eq!(fake.lock().unwrap().sections[&shared].1.len(), 2);
    assert_eq!(fake.lock().unwrap().names(), ["Tachyon to API"]);

    // Another name in the settings: a new section, and the old one stays as it is.
    let renamed = client(&server, "API chats", &file);
    renamed.create_session(true).await.unwrap();
    let fake = fake.lock().unwrap();
    assert_eq!(fake.names(), ["Tachyon to API", "API chats"]);
    assert_eq!(fake.sections[&shared].1.len(), 2);
    assert_eq!(fake.sections["section2"].1.len(), 1);
}

#[tokio::test]
async fn a_section_that_is_gone_is_made_anew() {
    let (server, fake) = start().await;
    let file = section_file("gone");
    let pool_file = file.with_file_name("session-pool.json");
    let mut app = client_with_pool(&server, "Tachyon to API", &file, Some(pool_file.clone()));
    Arc::get_mut(&mut app.inner).unwrap().settings.session_pool = 2;
    app.fill_pool();
    app.settle().await;
    let ahead = crate::tachyon::read_tab_ids(&pool_file);
    assert_eq!(ahead.len(), 2);

    // Deleted on Tachyon's page, with the chats created ahead in it.
    fake.lock().unwrap().sections.clear();
    let (chat, _) = app.create_session(true).await.unwrap();
    app.settle().await;
    let fake = fake.lock().unwrap();
    assert_eq!(fake.names(), ["Tachyon to API"]);
    assert!(fake.loose.is_empty());
    // The request's chat and two new ones created ahead: none of the old ones is handed out.
    let held = &fake.sections["section2"].1;
    let pooled = crate::tachyon::read_tab_ids(&pool_file);
    assert_eq!((held.len(), pooled.len()), (3, 2), "{held:?} {pooled:?}");
    assert!(held.contains(&chat) && pooled.iter().all(|tab| held.contains(tab) && !ahead.contains(tab)));
}

#[tokio::test]
async fn without_the_section_no_chat_is_created() {
    let (server, fake) = start().await;
    fake.lock().unwrap().refuse_sections = Some(500);
    let mut app = client(&server, "Tachyon to API", &section_file("refused"));
    Arc::get_mut(&mut app.inner).unwrap().settings.session_pool = 2;
    let error = app.create_session(true).await.unwrap_err();
    assert_eq!(error.status, 500);
    assert!(error.message.starts_with("cannot put the chat into the Tachyon section \"Tachyon to API\""), "{}", error.message);
    // Nor one created ahead.
    app.fill_pool();
    app.settle().await;
    let fake = fake.lock().unwrap();
    assert!(fake.loose.is_empty() && fake.log.is_empty(), "{:?}", fake.log);
}

#[tokio::test]
async fn the_section_is_deleted_only_when_no_chat_is_left_in_it() {
    let (server, fake) = start().await;
    let file = section_file("emptied");
    let app = client(&server, "Tachyon to API", &file);
    let (chat, _) = app.create_session(true).await.unwrap();

    // A chat is left in it (kept for an attachment, or the user's own): it stays.
    app.delete_empty_section().await;
    assert_eq!(fake.lock().unwrap().names(), ["Tachyon to API"]);
    assert!(file.exists());

    app.delete_tab(&chat).await;
    app.delete_empty_section().await;
    assert_eq!(fake.lock().unwrap().log.last().unwrap(), "delete Tachyon to API with 0 chat(s)");
    assert!(!file.exists());
    app.delete_empty_section().await; // nothing to delete, nothing asked
    assert!(fake.lock().unwrap().sections.is_empty());

    // Logging out deletes the chats created ahead, then the section they left empty.
    let mut app = client(&server, "Tachyon to API", &file);
    Arc::get_mut(&mut app.inner).unwrap().settings.session_pool = 2;
    app.fill_pool();
    app.settle().await;
    assert_eq!(fake.lock().unwrap().sections["section2"].1.len(), 2);
    app.sign_out(async {}).await;
    assert!(fake.lock().unwrap().sections.is_empty());
    assert!(!file.exists());
}
