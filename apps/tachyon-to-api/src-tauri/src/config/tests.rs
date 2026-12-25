use super::*;
use app_shared::knowledge::{McpClients, SharePoint, Smb, Teams, BACKLOG_URL, CONFLUENCE_URL, JIRA_URL, SHAREPOINT_URL, SMB_SERVER};
use crate::routing::McpClient;

#[test]
fn empty_file_gives_defaults() {
    let cfg = Config::parse("").unwrap();
    assert_eq!(cfg, Config::default());
    assert_eq!(cfg.server.port, 8787);
    assert_eq!(cfg.models.default, "latest:CLAUDE_SONNET");
    assert_eq!(cfg.tachyon.session_pool, 2);
    assert_eq!(cfg.tachyon.section, "Tachyon to API");
    assert!(!cfg.routing.claude_code && !cfg.routing.opencode);
    assert!(cfg.routing.enabled);
}

#[test]
fn the_master_switch_pauses_the_client_switches() {
    // A config.toml from before the master switch: routing is not paused.
    let mut routing = Config::parse("[routing]\nclaude_code = true\n").unwrap().routing;
    assert!(routing.enabled);
    assert!(routing.wanted(Client::ClaudeCode) && !routing.wanted(Client::Opencode));
    routing.enabled = false;
    assert!(!routing.wanted(Client::ClaudeCode));
    assert!(routing.switch(Client::ClaudeCode)); // kept for when it is on again
    routing.set_switch(Client::Opencode, true);
    assert!(routing.opencode && !routing.wanted(Client::Opencode));
}

#[test]
fn saved_settings_load_back() {
    let path = std::env::temp_dir().join(format!("tachyon-to-api-config-{}.toml", std::process::id()));
    let mut cfg = Config::default();
    cfg.routing.claude_code = true;
    cfg.server.port = 8790;
    cfg.save(&path).unwrap();
    assert_eq!(Config::load(&path).unwrap(), cfg);
    let _ = std::fs::remove_file(path);
}

#[test]
fn partial_file_overrides_only_given_keys() {
    let cfg = Config::parse(
        r#"
            [server]
            port = 8788
            [tachyon]
            base_url = "https://example.test/"
            [effort]
            default = "high"
            rounding = "DOWN"
            budget_thresholds = [{ below = 100, effort = "light" }]
            [models]
            aliases = [{ pattern = "gpt-*", target = "GPT_6_LUNA" }]
            [models.capacity]
            gpt_7 = 2400000
            [obsolete]
            cookie_file = "cookie.txt"
            "#,
    )
    .unwrap();
    assert_eq!(cfg.server.port, 8788);
    assert_eq!(cfg.server.host, "127.0.0.1");
    assert_eq!(cfg.tachyon.base_url, "https://example.test");
    assert_eq!(cfg.tachyon.workspace, "your_workspace");
    assert_eq!(cfg.effort.default, "HIGH");
    assert_eq!(cfg.effort.rounding, "down");
    assert_eq!(cfg.effort.thresholds(), vec![(100, "LIGHT".to_string())]);
    assert_eq!(cfg.models.aliases, vec![ModelAlias::new("gpt-*", "GPT_6_LUNA")]);
    assert_eq!(cfg.models.default, "latest:CLAUDE_SONNET");
    assert_eq!(cfg.models.capacity, BTreeMap::from([("GPT_7".to_string(), 2_400_000)]));
}

#[test]
fn invalid_values_are_rejected() {
    for bad in [
        "[effort]\ndefault = \"huge\"",
        "[effort]\nrounding = \"sideways\"",
        "[effort]\nbudget_thresholds = [{ below = 1, effort = \"x\" }]",
        "[tachyon]\ntool_namespaces = []",
        "[ui]\nlanguage = \"fr\"",
        "[tachyon]\ntimeout_seconds = -1",
        "[login]\ntimeout_seconds = 0",
        "[tachyon]\ntimeout_seconds = 1e20", // more than a Duration holds
        "[server]\nport = 0",
        "[models]\ndefault = \"\"",
        "[models.capacity]\nGPT_7 = 5",
        &format!("[tachyon]\nsection = \"{}\"", "x".repeat(SECTION_NAME_MAX + 1)),
    ] {
        assert!(matches!(Config::parse(bad), Err(ConfigError::Invalid(_))), "{bad}");
    }
    assert!(matches!(Config::parse("[server]\nport = \"x\""), Err(ConfigError::Parse { .. })));
}

#[test]
fn the_section_always_has_a_name() {
    let named = |text: &str| Config::parse(text).unwrap().tachyon.section;
    assert_eq!(named("[tachyon]\nsection = \"  \""), SECTION);
    assert_eq!(named("[tachyon]\nsection = \" API chats \""), "API chats");
    let longest = "分".repeat(SECTION_NAME_MAX); // counted in characters, not bytes
    assert_eq!(named(&format!("[tachyon]\nsection = \"{longest}\"")), longest);
}

#[test]
fn knowledge_sources_keep_their_default_urls() {
    let cfg = Config::parse(
        "[knowledge]
mcp = true
[knowledge.jira]
token = \" abc \"
[knowledge.bitbucket]
url = \"https://git.example.test/bb/\"
",
    )
    .unwrap();
    assert!(cfg.knowledge.mcp);
    // Each of the three has the search while the MCP switch is on, unless its own switch is off.
    assert_eq!(cfg.knowledge.clients, McpClients { claude_code: true, codex: true, opencode: true, kiro: true });
    let off = Config::parse("[knowledge.clients]
kiro = false
").unwrap().knowledge.clients;
    assert_eq!(off, McpClients { claude_code: true, codex: true, opencode: true, kiro: false });
    assert!(off.get(McpClient::Opencode) && !off.get(McpClient::Kiro));
    assert_eq!(cfg.knowledge.confluence.url, CONFLUENCE_URL);
    assert_eq!(cfg.knowledge.jira.url, JIRA_URL); // a table without url keeps the default
    assert_eq!(cfg.knowledge.jira.token, "abc");
    assert_eq!(cfg.knowledge.bitbucket.url, "https://git.example.test/bb");
    assert_eq!(cfg.knowledge.backlog.url, BACKLOG_URL);
    assert_eq!(cfg.knowledge.smb, Smb { enabled: true, server: SMB_SERVER.into() });
    let cfg = Config::parse("[knowledge.smb]
enabled = false
server = '\\\\FS01\\'
").unwrap();
    assert_eq!(cfg.knowledge.smb, Smb { enabled: false, server: "FS01".into() });
    assert!(matches!(Config::parse("[knowledge.smb]
server = 'fs01/share'
"), Err(ConfigError::Invalid(_))));
    // Teams is off until the user switches it on.
    assert_eq!(cfg.knowledge.teams, Teams::default());
    let cfg = Config::parse("[knowledge.teams]
enabled = true
excluded = ['19:a@thread.v2']
").unwrap();
    assert_eq!(cfg.knowledge.teams, Teams { enabled: true, excluded: vec!["19:a@thread.v2".into()], included: Vec::new() });
    assert!(matches!(Config::parse("[knowledge.jira]
url = \"jira\"
"), Err(ConfigError::Invalid(_))));
    // SharePoint: its address, and whether the user connected it (there is no token).
    assert_eq!(cfg.knowledge.sharepoint, SharePoint { url: SHAREPOINT_URL.into(), connected: false });
    let cfg = Config::parse("[knowledge.sharepoint]
url = \" https://example.sharepoint.com/ \"
connected = true
").unwrap();
    assert_eq!(cfg.knowledge.sharepoint, SharePoint { url: "https://example.sharepoint.com".into(), connected: true });
    assert!(matches!(Config::parse("[knowledge.sharepoint]
url = \"example.sharepoint.com\"
"), Err(ConfigError::Invalid(_))));
}

#[test]
fn missing_file_gives_defaults() {
    let path = std::env::temp_dir().join("tachyon-to-api-no-such-config.toml");
    assert_eq!(Config::load(&path).unwrap(), Config::default());
}

#[test]
fn teams_chats_are_left_out_by_the_nearest_level() {
    let mut teams = Teams::default();
    let (chat, other, direct) = (["c1", "team:t", "kind:channel"], ["c2", "team:t", "kind:channel"], ["d1", "kind:one_to_one"]);
    assert!(!teams.out(&chat));
    // One chat, then its whole team: the team's word covers those that come later, too.
    teams.choose("c1", &chat[1..], &[], true);
    assert!(teams.out(&chat) && !teams.out(&other));
    teams.choose("team:t", &["kind:channel"], &["c1".into(), "c2".into()], true);
    assert_eq!(teams.excluded, ["team:t"]);
    assert!(teams.out(&chat) && teams.out(&["new", "team:t", "kind:channel"]) && !teams.out(&direct));
    // One of it back in is an exception; out again, it is none.
    teams.choose("c2", &other[1..], &[], false);
    assert!(teams.out(&chat) && !teams.out(&other));
    assert_eq!(teams.included, ["c2"]);
    teams.choose("c2", &other[1..], &[], true);
    assert!(teams.out(&other) && teams.included.is_empty());
    // A kind with all in it, and back.
    teams.choose("kind:channel", &[], &["team:t".into(), "c1".into(), "c2".into()], true);
    assert_eq!(teams.excluded, ["kind:channel"]);
    teams.choose("team:t", &["kind:channel"], &["c1".into(), "c2".into()], false);
    assert!(!teams.out(&chat) && teams.out(&["x", "team:u", "kind:channel"]));
    teams.choose("kind:channel", &[], &["team:t".into(), "c1".into(), "c2".into()], false);
    assert_eq!(teams, Teams::default());
}
