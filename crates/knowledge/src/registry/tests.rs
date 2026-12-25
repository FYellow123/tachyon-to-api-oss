use super::*;
use app_shared::clients::Client;

struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        Self { dir: app_shared::testing::temp_dir("registry") }
    }

    fn claude(&self) -> PathBuf {
        self.dir.join("claude").join("settings.json")
    }

    fn codex(&self) -> PathBuf {
        self.dir.join("codex").join("config.toml")
    }

    fn opencode(&self) -> PathBuf {
        opencode_config_in(&self.dir.join("opencode"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn put(path: &Path, text: &str) {
    write(path, text).unwrap();
}

fn read_json(path: &Path) -> Value {
    Value::Object(app_shared::config_files::loads(&read(path).unwrap().unwrap()).unwrap())
}

fn registry(s: &Scratch) -> McpRegistry {
    McpRegistry::new(s.dir.join(".claude.json"), s.claude(), s.codex(), s.dir.join("opencode"), kiro(s))
}

fn kiro(s: &Scratch) -> std::path::PathBuf {
    s.dir.join(".kiro").join("settings").join("mcp.json")
}

#[test]
fn registering_adds_the_server_and_its_permission_and_takes_them_back() {
    let s = Scratch::new();
    let claude_json = s.dir.join(".claude.json");
    put(&claude_json, r#"{"numStartups": 3, "mcpServers": {"other": {"type": "stdio", "command": "x"}}}"#);
    put(&s.claude(), r#"{"permissions": {"allow": ["Bash(git status)"]}, "model": "opus"}"#);
    let r = registry(&s);

    assert!(r.register(Client::ClaudeCode, "http://127.0.0.1:8787", None).unwrap());
    let global = read_json(&claude_json);
    assert_eq!(global["mcpServers"]["tachyon-to-api"], json!({"type": "http", "url": "http://127.0.0.1:8787/mcp"}));
    assert_eq!(global["mcpServers"]["other"]["command"], "x");
    assert_eq!(global["numStartups"], 3);
    assert_eq!(read_json(&s.claude())["permissions"]["allow"], json!(["Bash(git status)", "mcp__tachyon-to-api"]));
    // Nothing to change: nothing written.
    assert!(!r.register(Client::ClaudeCode, "http://127.0.0.1:8787", None).unwrap());
    // A new port and an API key.
    assert!(r.register(Client::ClaudeCode, "http://127.0.0.1:8788", Some("k")).unwrap());
    assert_eq!(
        read_json(&claude_json)["mcpServers"]["tachyon-to-api"],
        json!({"type": "http", "url": "http://127.0.0.1:8788/mcp", "headers": {"Authorization": "Bearer k"}})
    );

    assert!(r.unregister(Client::ClaudeCode).unwrap());
    let global = read_json(&claude_json);
    assert!(global["mcpServers"].get("tachyon-to-api").is_none());
    assert_eq!(global["mcpServers"]["other"]["command"], "x");
    assert_eq!(read_json(&s.claude()), json!({"permissions": {"allow": ["Bash(git status)"]}, "model": "opus"}));
    assert!(!r.unregister(Client::ClaudeCode).unwrap());
}

#[test]
fn claude_code_may_read_the_files_handed_over_while_registered() {
    assert_eq!(
        claude_read_rule(Path::new(r"C:\Users\a b\AppData\Local\com.x\originals")),
        "Read(//c/Users/a b/AppData/Local/com.x/originals/**)"
    );
    assert_eq!(claude_read_rule(Path::new("/Users/a/Library/Application Support/com.x/originals/")), "Read(//Users/a/Library/Application Support/com.x/originals/**)");

    let s = Scratch::new();
    put(&s.claude(), r#"{"permissions": {"allow": ["mcp__tachyon-to-api", "Bash(git status)"]}}"#);
    let originals = s.dir.join("originals");
    let rule = claude_read_rule(&originals);
    let r = registry(&s).reading(originals);
    // Registered by an earlier version, without the rule: it is added.
    assert!(r.register(Client::ClaudeCode, "http://127.0.0.1:8787", None).unwrap());
    assert_eq!(read_json(&s.claude())["permissions"]["allow"], json!(["mcp__tachyon-to-api", "Bash(git status)", rule]));
    assert!(!r.register(Client::ClaudeCode, "http://127.0.0.1:8787", None).unwrap());
    assert!(r.unregister(Client::ClaudeCode).unwrap());
    assert_eq!(read_json(&s.claude()), json!({"permissions": {"allow": ["Bash(git status)"]}}));
}

#[test]
fn opencode_gets_a_remote_server_with_a_longer_timeout() {
    let s = Scratch::new();
    let r = registry(&s);
    // No config yet: unregistering creates nothing, registering creates opencode.jsonc.
    assert!(!r.unregister(Client::Opencode).unwrap());
    assert!(!s.opencode().exists());
    assert!(r.register(Client::Opencode, "http://127.0.0.1:8787", None).unwrap());
    assert_eq!(
        read_json(&s.opencode())["mcp"]["servers"]["tachyon-to-api"],
        json!({"type": "remote", "url": "http://127.0.0.1:8787/mcp", "oauth": false, "timeout": {"execution": 150_000}})
    );
    assert!(r.unregister(Client::Opencode).unwrap());
    assert_eq!(read_json(&s.opencode()), json!({}));
}

#[test]
fn kiro_gets_the_server_with_its_tools_auto_approved() {
    let s = Scratch::new();
    let r = registry(&s);
    // No config yet: unregistering creates nothing; registering creates settings/mcp.json.
    assert!(!r.unregister_kiro().unwrap());
    assert!(!kiro(&s).exists());
    assert!(r.register_kiro("http://127.0.0.1:8787", None).unwrap());
    assert_eq!(read_json(&kiro(&s)), json!({"mcpServers": {"tachyon-to-api": {"url": "http://127.0.0.1:8787/mcp", "autoApprove": ["*"]}}}));
    assert!(!r.register_kiro("http://127.0.0.1:8787", None).unwrap());
    // The user's other servers stay.
    put(&kiro(&s), r#"{"mcpServers": {"fetch": {"command": "uvx", "args": ["mcp-server-fetch"]}, "tachyon-to-api": {"url": "x"}}}"#);
    assert!(r.register_kiro("http://127.0.0.1:8788", Some("k")).unwrap());
    let data = read_json(&kiro(&s));
    assert_eq!(data["mcpServers"]["fetch"]["command"], "uvx");
    assert_eq!(
        data["mcpServers"]["tachyon-to-api"],
        json!({"url": "http://127.0.0.1:8788/mcp", "autoApprove": ["*"], "headers": {"Authorization": "Bearer k"}})
    );
    assert!(r.unregister_kiro().unwrap());
    assert_eq!(read_json(&kiro(&s)), json!({"mcpServers": {"fetch": {"command": "uvx", "args": ["mcp-server-fetch"]}}}));
}

#[test]
fn each_of_the_three_by_its_own_name() {
    let s = Scratch::new();
    let r = registry(&s);
    for client in McpClient::ALL {
        assert!(r.register(client, "http://127.0.0.1:8787", None).unwrap(), "{}", client.id());
    }
    assert_eq!(read_json(&kiro(&s))["mcpServers"]["tachyon-to-api"]["url"], "http://127.0.0.1:8787/mcp");
    // One taken out: the other two keep it.
    assert!(r.unregister(McpClient::Kiro).unwrap());
    assert_eq!(read_json(&kiro(&s)), json!({}));
    assert_eq!(read_json(&s.dir.join(".claude.json"))["mcpServers"]["tachyon-to-api"]["type"], "http");
    assert!(!r.register(Client::Opencode, "http://127.0.0.1:8787", None).unwrap());
    assert_eq!(McpClient::ALL.map(McpClient::id), ["claude_code", "codex", "opencode", "kiro"]);
    assert_eq!(McpClient::ALL.map(McpClient::client), [Some(Client::ClaudeCode), Some(Client::Codex), Some(Client::Opencode), None]);
}

#[test]
fn what_the_user_set_in_kiro_is_kept() {
    let s = Scratch::new();
    let r = registry(&s);
    // Switched off and narrowed in Kiro's MCP panel, at an old port, with a key since removed.
    put(
        &kiro(&s),
        r#"{"mcpServers": {"tachyon-to-api": {"url": "http://127.0.0.1:8787/mcp", "disabled": true, "autoApprove": ["search"], "headers": {"Authorization": "Bearer old"}}}}"#,
    );
    assert!(r.register_kiro("http://127.0.0.1:8788", None).unwrap());
    assert_eq!(
        read_json(&kiro(&s))["mcpServers"]["tachyon-to-api"],
        json!({"url": "http://127.0.0.1:8788/mcp", "disabled": true, "autoApprove": ["search"]})
    );
    assert!(!r.register_kiro("http://127.0.0.1:8788", None).unwrap());
}

#[test]
fn a_broken_file_is_left_alone() {
    let s = Scratch::new();
    put(&s.dir.join(".claude.json"), "{ not json");
    assert!(registry(&s).register(Client::ClaudeCode, "http://127.0.0.1:8787", None).is_err());
    assert_eq!(std::fs::read_to_string(s.dir.join(".claude.json")).unwrap(), "{ not json");
}

#[test]
fn codex_gets_the_server_with_its_tools_approved() {
    let s = Scratch::new();
    let theirs = "# mine\nmodel = \"x\"\n\n[mcp_servers.docs]\nurl = \"https://docs\"\n";
    put(&s.codex(), theirs);
    let r = registry(&s);
    assert!(r.register(Client::Codex, "http://127.0.0.1:8787", Some("k")).unwrap());
    let text = std::fs::read_to_string(s.codex()).unwrap();
    assert!(text.starts_with(theirs), "{text}");
    let servers = Format::Toml.loads(&text).unwrap()["mcp_servers"].clone();
    assert_eq!(
        servers["tachyon-to-api"],
        json!({"url": "http://127.0.0.1:8787/mcp", "tool_timeout_sec": 150, "default_tools_approval_mode": "approve", "http_headers": {"Authorization": "Bearer k"}})
    );
    assert!(!r.register(Client::Codex, "http://127.0.0.1:8787", Some("k")).unwrap());
    assert!(r.unregister(Client::Codex).unwrap());
    assert_eq!(std::fs::read_to_string(s.codex()).unwrap(), theirs);
}
