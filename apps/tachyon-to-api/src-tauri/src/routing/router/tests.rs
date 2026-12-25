use serde_json::{json, Value};

use super::*;
use crate::routing::proxy_url;
use crate::routing::test_support::*;

#[test]
fn apply_then_restore_is_byte_exact() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    put(&s.opencode(), OPENCODE_ORIGINAL);

    s.apply_all(&target(&["CLAUDE_OPUS_5_5", "GEMINI_4_ARGON"]));
    assert_eq!(s.router.routed(), Client::ALL);
    let settings = read_json(&s.claude());
    assert_eq!(
        settings["env"],
        json!({
            "NO_PROXY": "localhost,127.0.0.1",
            "no_proxy": "localhost,127.0.0.1",
            "ANTHROPIC_BASE_URL": "http://127.0.0.1:8787",
            "ANTHROPIC_AUTH_TOKEN": "tachyon-proxy",
        })
    );
    assert_eq!(settings["model"], "opus");
    assert_eq!(settings["modelPicker"]["replaceBuiltInOptions"], true);
    let oc = read_json(&s.opencode());
    assert_eq!(oc["model"], "tachyon/CLAUDE_OPUS_5_5");
    let variants = &oc["providers"]["tachyon"]["models"]["GEMINI_4_ARGON"]["variants"];
    let ids: Vec<&str> = variants.as_array().unwrap().iter().map(|v| v["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["light", "medium", "max"]);

    s.router.restore(None);
    assert_eq!(std::fs::read(s.claude()).unwrap(), CLAUDE_ORIGINAL.as_bytes());
    assert_eq!(std::fs::read(s.opencode()).unwrap(), OPENCODE_ORIGINAL.as_bytes());
    assert!(!s.state_exists());
    assert!(s.router.routed().is_empty());
}

#[test]
fn a_session_that_was_there_while_routed_is_not_in_the_way() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    // A session of Claude Code that runs: this test's own process.
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis();
    let session = format!("{{\"pid\":{},\"startedAt\":{now}}}", std::process::id());
    put(&s.dir.join("claude").join("sessions").join("1.json"), &session);
    assert_eq!(s.router.sessions_in_the_way(), 1);

    // Only the keys for the MCP server: that is no routing, and its end changes nothing.
    let t = target(&["CLAUDE_OPUS_5_5"]);
    assert!(s.router.apply_local(&t).unwrap());
    s.router.restore(None);
    assert_eq!(s.router.sessions_in_the_way(), 1);

    // Routed and restored: the session has the proxy's address from then on.
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    s.router.restore(None);
    assert_eq!(s.router.sessions_in_the_way(), 0);
}

#[test]
fn clients_are_switched_independently() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    put(&s.opencode(), OPENCODE_ORIGINAL);
    let t = target(&["CLAUDE_OPUS_5_5"]);
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    let routed_claude = std::fs::read(s.claude()).unwrap();
    s.router.apply(Client::Opencode, &t).unwrap();
    assert_eq!(std::fs::read(s.claude()).unwrap(), routed_claude); // untouched

    s.router.restore(Some(Client::Opencode));
    assert_eq!(std::fs::read(s.opencode()).unwrap(), OPENCODE_ORIGINAL.as_bytes());
    assert_eq!(std::fs::read(s.claude()).unwrap(), routed_claude);
    assert_eq!(s.router.routed(), [Client::ClaudeCode]);

    s.router.restore(Some(Client::Opencode)); // nothing left to do for it
    s.router.restore(None);
    assert_eq!(std::fs::read(s.claude()).unwrap(), CLAUDE_ORIGINAL.as_bytes());
    assert!(!s.state_exists());
}

#[test]
fn restore_keeps_edits_made_while_routed() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    s.router.apply(Client::ClaudeCode, &target(&[])).unwrap();

    // Claude Code rewrites its settings during the session (e.g. /model).
    let mut settings = read_json(&s.claude());
    settings["model"] = json!("sonnet");
    put(&s.claude(), &settings.to_string());

    s.router.restore(None);
    assert_eq!(read_json(&s.claude()), json!({"model": "sonnet", "env": {"NO_PROXY": "localhost"}}));
    assert!(!s.opencode().exists());
}

#[test]
fn restore_leaves_the_keys_someone_changed_since_we_wrote_them() {
    let s = Scratch::new();
    put(&s.claude(), r#"{"env": {"ANTHROPIC_API_KEY": "sk-old", "ANTHROPIC_BASE_URL": "https://gateway.example"}}"#);
    s.router.apply(Client::ClaudeCode, &target(&["GPT_6_LUNA"])).unwrap();

    // The app is not running (it was killed): the user puts a new key and another address in by hand.
    let mut settings = read_json(&s.claude());
    settings["env"]["ANTHROPIC_API_KEY"] = json!("sk-new");
    settings["env"]["ANTHROPIC_BASE_URL"] = json!("https://other.example");
    put(&s.claude(), &settings.to_string());

    // Theirs stay (not what they had before routing); every key that still held ours is undone.
    s.router.restore(None);
    assert_eq!(
        read_json(&s.claude()),
        json!({"env": {"ANTHROPIC_API_KEY": "sk-new", "ANTHROPIC_BASE_URL": "https://other.example"}})
    );
}

#[test]
fn a_model_of_ours_never_outlives_the_routing() {
    let s = Scratch::new();
    put(&s.opencode(), r#"{"model": "anthropic/claude-sonnet-4-5"}"#);
    s.router.apply(Client::Opencode, &target(&["CLAUDE_OPUS_5_5", "GPT_6_LUNA"])).unwrap();

    // Another model of the Tachyon provider is made the default by hand: not what we wrote, but
    // no use without the provider.
    let mut config = read_json(&s.opencode());
    config["model"] = json!("tachyon/GPT_6_LUNA");
    put(&s.opencode(), &config.to_string());

    s.router.restore(None);
    assert_eq!(read_json(&s.opencode()), json!({"model": "anthropic/claude-sonnet-4-5"}));
}

#[test]
fn missing_files_are_removed_again() {
    let s = Scratch::new();
    s.apply_all(&target(&["CLAUDE_HAIKU_5_5"]));
    assert!(s.claude().exists() && s.opencode().exists());
    s.router.restore(None);
    assert!(!s.claude().exists() && !s.opencode().exists());
}

#[test]
fn leftover_state_is_restored_before_applying_again() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    s.router.apply(Client::ClaudeCode, &target(&[])).unwrap();
    // A crash: the state file stays, then a new run applies again.
    s.router.apply(Client::ClaudeCode, &target(&[])).unwrap();
    s.router.restore(None);
    assert_eq!(std::fs::read(s.claude()).unwrap(), CLAUDE_ORIGINAL.as_bytes());
}

#[test]
fn unparseable_config_is_left_alone() {
    let s = Scratch::new();
    put(&s.claude(), "{ not json");
    assert!(s.router.apply(Client::ClaudeCode, &target(&[])).is_err());
    assert!(s.router.routed().is_empty() && !s.state_exists());
    s.router.restore(None);
    assert_eq!(std::fs::read_to_string(s.claude()).unwrap(), "{ not json");
}

#[test]
fn refresh_follows_model_list_and_still_restores_exactly() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    put(&s.opencode(), OPENCODE_ORIGINAL);
    s.apply_all(&target(&["CLAUDE_OPUS_5_5"]));
    assert!(s.router.refresh(&target(&["CLAUDE_OPUS_5_5"]), Force::NONE).is_empty()); // nothing changed

    let changed = s.router.refresh(&target(&["CLAUDE_OPUS_5_5", "CLAUDE_OPUS_6"]), Force::NONE);
    assert_eq!(changed, Client::ALL);
    let oc = read_json(&s.opencode());
    assert_eq!(oc["model"], "tachyon/CLAUDE_OPUS_6");
    let models: Vec<&String> = oc["providers"]["tachyon"]["models"].as_object().unwrap().keys().collect();
    assert_eq!(models, ["CLAUDE_OPUS_5_5", "CLAUDE_OPUS_6"]);
    let rows = read_json(&s.claude())["modelPicker"]["options"].clone();
    let ids: Vec<&str> = rows.as_array().unwrap().iter().map(|r| r["model"].as_str().unwrap()).collect();
    assert_eq!(ids, ["tachyon/claude-opus-5-5", "tachyon/claude-opus-6"]);

    s.router.restore(None);
    assert_eq!(std::fs::read(s.claude()).unwrap(), CLAUDE_ORIGINAL.as_bytes());
    assert_eq!(std::fs::read(s.opencode()).unwrap(), OPENCODE_ORIGINAL.as_bytes());
}

#[test]
fn refresh_follows_a_new_address() {
    let s = Scratch::new();
    s.router.apply(Client::ClaudeCode, &target(&[])).unwrap();
    let mut moved = target(&[]);
    moved.url = proxy_url("0.0.0.0", 8790);
    assert_eq!(s.router.refresh(&moved, Force::NONE), [Client::ClaudeCode]);
    assert_eq!(read_json(&s.claude())["env"]["ANTHROPIC_BASE_URL"], "http://127.0.0.1:8790");
    s.router.restore(None);
    assert!(!s.claude().exists());
}

#[test]
fn refresh_after_foreign_edit_keeps_that_edit_on_restore() {
    let s = Scratch::new();
    put(&s.opencode(), OPENCODE_ORIGINAL);
    s.router.apply(Client::Opencode, &target(&["CLAUDE_OPUS_5_5"])).unwrap();
    let mut config = read_json(&s.opencode());
    config["theme"] = json!("dark"); // user edit
    put(&s.opencode(), &config.to_string());
    s.router.refresh(&target(&["CLAUDE_OPUS_6"]), Force::NONE);
    s.router.restore(None);
    assert_eq!(
        read_json(&s.opencode()),
        json!({"$schema": "https://opencode.ai/config.json", "theme": "dark"})
    );
}

#[test]
fn only_the_mcp_server_keeps_this_pc_out_of_a_proxy_and_nothing_else() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    let t = target(&["CLAUDE_OPUS_5_5"]);
    assert!(s.router.apply_local(&t).unwrap());
    assert_eq!(
        read_json(&s.claude()),
        json!({"model": "opus", "env": {"NO_PROXY": "localhost,127.0.0.1", "no_proxy": "localhost,127.0.0.1"}})
    );
    assert!(s.router.routed().is_empty()); // not routing
    assert!(!s.router.apply_local(&t).unwrap()); // nothing new

    // The app listens somewhere else now.
    let mut moved = target(&[]);
    moved.url = proxy_url("192.168.1.5", 8787);
    assert!(s.router.apply_local(&moved).unwrap());
    assert_eq!(read_json(&s.claude())["env"]["NO_PROXY"], "localhost,127.0.0.1,192.168.1.5");

    // Routing takes over (it sets the same keys) and gives back the user's file.
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    assert_eq!(s.router.routed(), [Client::ClaudeCode]);
    assert!(!s.router.apply_local(&t).unwrap());
    assert!(s.router.restore_local().is_empty());
    assert_eq!(read_json(&s.claude())["env"]["ANTHROPIC_BASE_URL"], "http://127.0.0.1:8787"); // still routed
    s.router.restore(None);
    assert_eq!(std::fs::read(s.claude()).unwrap(), CLAUDE_ORIGINAL.as_bytes());

    // Without routing: taken back as it was, and the state file with it.
    assert!(s.router.apply_local(&t).unwrap());
    assert!(s.router.restore_local().is_empty());
    assert_eq!(std::fs::read(s.claude()).unwrap(), CLAUDE_ORIGINAL.as_bytes());
    assert!(!s.state_exists());
}

#[test]
fn a_file_that_has_this_pc_in_no_proxy_is_not_written() {
    let s = Scratch::new();
    let theirs = r#"{"env": {"NO_PROXY": "127.0.0.1, localhost", "no_proxy": "127.0.0.1, localhost"}}"#;
    put(&s.claude(), theirs);
    assert!(!s.router.apply_local(&target(&[])).unwrap());
    assert_eq!(std::fs::read_to_string(s.claude()).unwrap(), theirs);
    assert!(!s.state_exists());
}

#[test]
fn restore_reports_what_it_could_not_put_back() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    s.router.apply(Client::ClaudeCode, &target(&[])).unwrap();
    put(&s.claude(), "{ broken by someone");
    let failed = s.router.restore(None);
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].0, Client::ClaudeCode);
    // What the file held before routing is not thrown away: it is tried again, and routing
    // waits for it...
    assert_eq!(s.router.restore(None).len(), 1);
    assert!(s.router.apply(Client::ClaudeCode, &target(&[])).is_err());
    assert!(s.state_exists());
    // ...until the file can be read again.
    put(&s.claude(), r#"{"mine": 1, "env": {"ANTHROPIC_BASE_URL": "http://127.0.0.1:8787"}}"#);
    assert!(s.router.restore(None).is_empty());
    assert!(!s.state_exists());
    let restored: Value = serde_json::from_str(&std::fs::read_to_string(s.claude()).unwrap()).unwrap();
    assert_eq!(restored["mine"], 1);
    assert!(restored["env"].get("ANTHROPIC_BASE_URL").is_none(), "{restored}");
}
