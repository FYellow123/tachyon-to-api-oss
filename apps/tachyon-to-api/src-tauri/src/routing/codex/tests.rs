use std::path::Path;

use super::*;
use crate::routing::test_support::*;
use crate::routing::{Client, Force};

const THEIRS: &str = "# mine\nmodel = \"gpt-6.1-sol\"\nmodel_reasoning_effort = \"low\" # cheap\n\n[projects.'c:\\x']\ntrust_level = \"trusted\"\n";

fn target_for(login: CodexLogin) -> Target {
    let mut target = target(&["CLAUDE_OPUS_5_5", "GPT_6_1_SOL"]);
    target.codex = CodexOwn { login, ..Default::default() };
    target
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn toml(s: &Scratch) -> Value {
    Value::Object(Format::Toml.loads(&text(&s.codex())).unwrap())
}

fn slugs(s: &Scratch) -> Vec<String> {
    let list: Value = serde_json::from_str(&text(&s.router.codex_catalog())).unwrap();
    list["models"].as_array().unwrap().iter().map(|m| str_of(&m["slug"]).to_string()).collect()
}

#[test]
fn without_a_login_everything_is_tachyons_until_it_is_put_back() {
    let s = Scratch::new();
    put(&s.codex(), THEIRS);
    s.router.apply(Client::Codex, &target_for(CodexLogin::None)).unwrap();
    let config = toml(&s);
    assert_eq!((str_of(&config["model"]), str_of(&config["model_provider"])), ("tachyon/claude-opus-5-5", "tachyon"));
    assert_eq!(config[EFFORT_KEY], "high");
    let provider = &config["model_providers"]["tachyon"];
    assert_eq!((str_of(&provider["base_url"]), str_of(&provider["experimental_bearer_token"])), ("http://127.0.0.1:8787/v1", "tachyon-proxy"));
    assert!(provider.get("requires_openai_auth").is_none(), "Codex would ask for a login");
    assert_eq!(config[CATALOG_KEY], s.router.codex_catalog().display().to_string());
    assert_eq!(slugs(&s), ["tachyon/claude-opus-5-5", "tachyon/gpt-6-1-sol"]);
    assert!(text(&s.codex()).contains("# cheap") && text(&s.codex()).contains("[projects.'c:\\x']"));
    assert!(!s.router.keeps_its_models(Client::Codex));
    assert!(s.router.restore(None).is_empty());
    assert_eq!(text(&s.codex()), THEIRS);
    assert!(!s.state_exists());
}

#[test]
fn with_a_chatgpt_login_only_the_address_changes() {
    let s = Scratch::new();
    put(&s.codex(), THEIRS);
    let mut target = target_for(CodexLogin::ChatGpt);
    s.router.apply(Client::Codex, &target).unwrap();
    let added = "openai_base_url = \"http://127.0.0.1:8787/codex\"\n";
    assert_eq!(text(&s.codex()).replace(added, ""), THEIRS);
    assert!(text(&s.codex()).contains(added) && !s.router.codex_catalog().exists());
    assert!(s.router.keeps_its_models(Client::Codex));
    // Codex takes an address with this end for ChatGPT's own, and goes there.
    assert!(!str_of(&toml(&s)["openai_base_url"]).ends_with("/backend-api/codex"));
    // The proxy gets a key: it is in the address, not as it is.
    target.api_key = "secret".into();
    assert_eq!(s.router.refresh(&target, Force::NONE), [Client::Codex]);
    let url = str_of(&toml(&s)["openai_base_url"]).to_string();
    assert!(url.starts_with("http://127.0.0.1:8787/codex/") && !url.contains("secret"), "{url}");
    s.router.restore(None);
    assert_eq!(text(&s.codex()), THEIRS);
}

#[test]
fn with_an_api_key_the_file_has_codexs_own_models_too() {
    let s = Scratch::new();
    let mut target = target_for(CodexLogin::ApiKey);
    assert_eq!(s.router.apply(Client::Codex, &target).unwrap_err().key, "codex.no_models");
    assert!(!s.codex().exists());
    target.codex.bundled = Some(json!({"models": [{"slug": "gpt-6.3-astra"}]}).to_string());
    s.router.apply(Client::Codex, &target).unwrap();
    let config = toml(&s);
    assert!(config.get("model").is_none() && config.get("model_provider").is_none());
    assert_eq!(config["openai_base_url"], "http://127.0.0.1:8787/codex");
    assert_eq!(slugs(&s), ["gpt-6.3-astra", "tachyon/claude-opus-5-5", "tachyon/gpt-6-1-sol"]);
    s.router.restore(None);
    assert!(!s.codex().exists());
}

#[test]
fn a_provider_of_the_users_is_replaced_whatever_the_login() {
    for theirs in ["model_provider = \"azure\"\n", "openai_base_url = \"https://gateway\"\n"] {
        let s = Scratch::new();
        put(&s.codex(), theirs);
        s.router.apply(Client::Codex, &target_for(CodexLogin::ChatGpt)).unwrap();
        assert_eq!(toml(&s)["model_provider"], "tachyon");
        s.router.restore(None);
        assert_eq!(text(&s.codex()), theirs);
    }
}

#[test]
fn a_login_that_comes_or_goes_routes_codex_anew() {
    let s = Scratch::new();
    put(&s.codex(), THEIRS);
    let mut target = target_for(CodexLogin::None);
    s.router.apply(Client::Codex, &target).unwrap();
    target.codex.login = CodexLogin::ChatGpt;
    assert_eq!(s.router.refresh(&target, Force::NONE), [Client::Codex]);
    assert_eq!(toml(&s)["model"], "gpt-6.1-sol");
    assert!(toml(&s).get("model_provider").is_none() && toml(&s).get(CATALOG_KEY).is_none());
    // Another kind of login takes another key: the file.
    target.codex.login = CodexLogin::ApiKey;
    target.codex.bundled = Some(json!({"models": [{"slug": "a"}]}).to_string());
    assert_eq!(s.router.refresh(&target, Force::NONE), [Client::Codex]);
    assert!(toml(&s).get(CATALOG_KEY).is_some());
    assert!(s.router.refresh(&target, Force::NONE).is_empty());
    target.codex.login = CodexLogin::None;
    s.router.refresh(&target, Force::NONE);
    assert_eq!(toml(&s)["model_provider"], "tachyon");
    s.router.restore(None);
    assert_eq!(text(&s.codex()), THEIRS);
}

#[test]
fn the_address_is_followed_when_the_list_cannot_be() {
    let s = Scratch::new();
    let mut target = target_for(CodexLogin::ApiKey);
    target.codex.bundled = Some(json!({"models": [{"slug": "a"}]}).to_string());
    s.router.apply(Client::Codex, &target).unwrap();
    let list = slugs(&s);
    target.codex.bundled = None; // Codex did not answer
    target.url = "http://127.0.0.1:9999".into();
    assert_eq!(s.router.refresh(&target, Force::NONE), [Client::Codex]);
    assert_eq!(toml(&s)["openai_base_url"], "http://127.0.0.1:9999/codex");
    assert_eq!(slugs(&s), list);
    // Told once, and again only after it has worked.
    assert_eq!(s.router.new_list_problem().unwrap().key, "codex.no_models");
    s.router.refresh(&target, Force::NONE);
    assert!(s.router.new_list_problem().is_none());
    // A login that came meanwhile waits for the list it needs.
    let s = Scratch::new();
    s.router.apply(Client::Codex, &target_for(CodexLogin::None)).unwrap();
    s.router.refresh(&target, Force::NONE);
    assert_eq!(toml(&s)["model_provider"], "tachyon");
    assert_eq!(toml(&s)["model_providers"]["tachyon"]["base_url"], "http://127.0.0.1:9999/v1");
}

#[test]
fn a_login_that_cannot_be_read_leaves_codex_as_it_is() {
    for login in [CodexLogin::None, CodexLogin::ChatGpt, CodexLogin::ApiKey] {
        let s = Scratch::new();
        put(&s.codex(), THEIRS);
        let mut target = target_for(login);
        target.codex.bundled = Some(json!({"models": [{"slug": "a"}]}).to_string());
        s.router.apply(Client::Codex, &target).unwrap();
        let routed = text(&s.codex());
        let unsure = target_for(CodexLogin::Unsure);
        assert!(s.router.refresh(&unsure, Force::NONE).is_empty(), "{login:?}");
        assert_eq!(text(&s.codex()), routed);
        assert!(s.router.new_list_problem().is_none());
    }
}

#[test]
fn a_model_of_ours_picked_in_codex_goes_with_the_routing() {
    let s = Scratch::new();
    put(&s.codex(), THEIRS);
    s.router.apply(Client::Codex, &target_for(CodexLogin::ChatGpt)).unwrap();
    // Codex's /model saves the model and its effort.
    put(&s.codex(), &text(&s.codex()).replace("gpt-6.1-sol", "tachyon/claude-opus-5-5").replace("\"low\"", "\"max\""));
    s.router.restore(None);
    assert_eq!(text(&s.codex()), THEIRS);
    // One of its own is the user's choice.
    s.router.apply(Client::Codex, &target_for(CodexLogin::ChatGpt)).unwrap();
    put(&s.codex(), &text(&s.codex()).replace("gpt-6.1-sol", "gpt-5.5").replace("\"low\"", "\"xhigh\""));
    s.router.restore(None);
    assert_eq!((str_of(&toml(&s)["model"]), str_of(&toml(&s)[EFFORT_KEY])), ("gpt-5.5", "xhigh"));
}

#[test]
fn the_defaults_follow_the_apps_while_they_are_ours() {
    let s = Scratch::new();
    let mut target = target_for(CodexLogin::None);
    s.router.apply(Client::Codex, &target).unwrap();
    target.default_model = "GPT_6_1_SOL".into();
    target.default_effort = "MAX".into();
    s.router.refresh(&target, Force { model: true, effort: true });
    let list: Value = serde_json::from_str(&text(&s.router.codex_catalog())).unwrap();
    let first = list["models"].as_array().unwrap().iter().min_by_key(|m| m["priority"].as_u64()).unwrap();
    assert_eq!(first["slug"], "tachyon/gpt-6-1-sol");
    assert_eq!((str_of(&toml(&s)["model"]), str_of(&toml(&s)[EFFORT_KEY])), ("tachyon/gpt-6-1-sol", "max"));
    put(&s.codex(), &text(&s.codex()).replace("\"max\"", "\"low\"")); // chosen in Codex
    target.default_effort = "HIGH".into();
    s.router.refresh(&target, Force::NONE);
    assert_eq!(toml(&s)[EFFORT_KEY], "low");
}

#[test]
fn the_login_is_what_codex_would_take_it_for() {
    let s = Scratch::new();
    let dir = s.dir.join("codex");
    let login = |auth: &str| {
        put(&dir.join("auth.json"), auth);
        login_in(&dir)
    };
    assert_eq!(login_in(&dir), Some(CodexLogin::None));
    let tokens = r#""tokens": {"access_token": "a", "refresh_token": "r"}"#;
    // An older Codex wrote no mode.
    assert_eq!(login(&format!(r#"{{"OPENAI_API_KEY": null, {tokens}}}"#)), Some(CodexLogin::ChatGpt));
    assert_eq!(login(r#"{"OPENAI_API_KEY": "sk-1"}"#), Some(CodexLogin::ApiKey));
    assert_eq!(login(&format!(r#"{{"auth_mode": "chatgpt", "OPENAI_API_KEY": "sk-1", {tokens}}}"#)), Some(CodexLogin::ChatGpt));
    assert_eq!(login(r#"{"auth_mode": "apikey", "OPENAI_API_KEY": "sk-1"}"#), Some(CodexLogin::ApiKey));
    assert_eq!(login(r#"{"OPENAI_API_KEY": null, "tokens": null}"#), Some(CodexLogin::None));
    for half in ["", r#"{"tokens": {"acc"#] {
        assert_eq!(login(half), Some(CodexLogin::Unsure), "being written");
    }
    put(&dir.join("auth.json"), "{}");
    // Kept in the system's keychain: Codex has to be asked.
    put(&codex_config_in(&dir), "cli_auth_credentials_store = \"keyring\"\n");
    assert_eq!(login_in(&dir), None);
}

#[test]
fn an_entry_says_what_the_model_takes() {
    let entries = codex_models(&["CLAUDE_OPUS_5_5".into(), "GEMINI_4_ARGON".into()], &HashMap::new(), "en", true);
    assert_eq!((str_of(&entries[0]["slug"]), str_of(&entries[0]["display_name"])), ("tachyon/claude-opus-5-5", "Claude Opus 5.5 (Tachyon)"));
    let efforts = |entry: &Value| entry["supported_reasoning_levels"].as_array().unwrap().iter().map(|l| str_of(&l["effort"]).to_string()).collect::<Vec<_>>();
    assert_eq!(efforts(&entries[0]), ["low", "medium", "high", "xhigh", "max"]);
    assert_eq!(efforts(&entries[1]), ["low", "medium", "max"]);
    assert_eq!(entries[1]["default_reasoning_level"], "max");
    assert_eq!(entries[0]["context_window"], context_window("CLAUDE_OPUS_5_5"));
    let less = without_max(&json!({"models": [entries[0], {"slug": "gpt", "supported_reasoning_levels": [{"effort": "max"}]}]}).to_string());
    let less: Value = serde_json::from_str(&less).unwrap();
    assert_eq!(efforts(&less["models"][0]).last().unwrap(), "xhigh");
    assert_eq!(efforts(&less["models"][1]), ["max"]);
}

#[test]
fn the_proxy_of_the_network_goes_into_its_env_file() {
    let s = Scratch::new();
    let env = s.dir.join("codex").join(".env");
    let theirs = "FOO=1\n";
    put(&env, theirs);
    let mut target = target_for(CodexLogin::None);
    assert!(!s.router.follow_codex_env(&target).unwrap());
    target.proxy.proxy = Some("http://proxy01.example:8080".into());
    assert!(s.router.follow_codex_env(&target).unwrap());
    assert_eq!(text(&env), "FOO=1\nHTTPS_PROXY=http://proxy01.example:8080\nHTTP_PROXY=http://proxy01.example:8080\n");
    assert!(s.router.routed().is_empty()); // not routing
    target.proxy.proxy = None; // at home
    assert!(s.router.follow_codex_env(&target).unwrap());
    assert_eq!(text(&env), theirs);
    // One of the user's stays.
    put(&env, "HTTPS_PROXY=http://mine:1\n");
    target.proxy.proxy = Some("http://proxy01.example:8080".into());
    s.router.follow_codex_env(&target).unwrap();
    assert_eq!(text(&env), "HTTPS_PROXY=http://mine:1\n");
    s.router.restore(None);
    assert_eq!(text(&env), "HTTPS_PROXY=http://mine:1\n");
}
