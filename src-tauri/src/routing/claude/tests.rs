use std::collections::HashMap;

use super::*;
use crate::routing::test_support::*;
use crate::routing::{Client, ClaudeOwn, Force};

#[test]
fn a_paid_model_shows_what_its_output_costs() {
    let now = json!({"isFree": false, "pricing": {"inputCreditPerThousandTokens": 0.5, "outputCreditPerThousandTokens": 2.0}});
    assert_eq!(describe(Some(&now), "en"), "Tachyon · 2 yen/1K tokens");
    let before = json!({"isFree": false, "pricePerThousandTokens": 3});
    assert_eq!(describe(Some(&before), "en"), "Tachyon · 3 yen/1K tokens");
    assert_eq!(describe(Some(&json!({"isFree": false})), "en"), "Tachyon");
}

#[test]
fn claude_picker_lists_every_tachyon_model() {
    let s = Scratch::new();
    let mut t = target(&["CLAUDE_OPUS_5_5", "GPT_6_LUNA"]);
    t.language = "zh";
    t.info = HashMap::from([
        (
            "CLAUDE_OPUS_5_5".to_string(),
            json!({"isFree": false, "pricing": {"inputCreditPerThousandTokens": 1.0, "cachedInputCreditPerThousandTokens": 0.05, "outputCreditPerThousandTokens": 4.0}, "isAcceptingImageInput": true}),
        ),
        (
            "GPT_6_LUNA".to_string(),
            json!({"isFree": true, "pricing": {"outputCreditPerThousandTokens": 0.0}, "isAcceptingImageInput": true}),
        ),
    ]);
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    assert_eq!(
        read_json(&s.claude())["modelPicker"]["options"],
        json!([
            {
                "model": "tachyon/claude-opus-5-5",
                "label": "Claude Opus 5.5",
                "description": "Tachyon · 4 日元/千 token · 支持图片",
            },
            {
                "model": "tachyon/gpt-6-luna[1m]", // Opus 4.6 handling with a 1M window
                "label": "GPT 6 Luna",
                "description": "Tachyon · 免费 · 支持图片",
                "behavesAs": "claude-opus-4-6",
            },
        ])
    );
}

#[ignore = "needs the measured model data the open-source edition leaves out"]
#[test]
fn rows_compact_before_tachyons_capacity_until_restored() {
    let s = Scratch::new();
    put(&s.claude(), r#"{"modelSettings": {"tachyon/gpt-6-luna": {"effortLevel": "max"}}}"#);
    let mut t = target(&["CLAUDE_OPUS_5_5", "GPT_6_LUNA", "OPENAI_O3"]);
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    assert_eq!(
        read_json(&s.claude())["modelSettings"],
        json!({
            "tachyon/gpt-6-luna": {"effortLevel": "max", "autoCompactWindow": 427_000},
            "tachyon/claude-opus-5-5": {"autoCompactWindow": 495_000},
            "tachyon/openai-o3": {"autoCompactWindow": 100_000}, // Claude Code's minimum
        })
    );

    // A model that shows up later gets its window too, and still goes away on restore.
    t.models.push("GEMINI_3_8_FLASH".into());
    let mut settings = read_json(&s.claude());
    settings["theme"] = json!("dark"); // some other edit: key-level restore
    put(&s.claude(), &settings.to_string());
    s.router.refresh(&t, Force::NONE);
    assert_eq!(read_json(&s.claude())["modelSettings"]["tachyon/gemini-3-8-flash"]["autoCompactWindow"], 675_000);
    s.router.restore(None);
    assert_eq!(
        read_json(&s.claude()),
        json!({"modelSettings": {"tachyon/gpt-6-luna": {"effortLevel": "max"}}, "theme": "dark"})
    );
}

#[test]
fn claude_picker_descriptions_follow_the_ui_language() {
    let s = Scratch::new();
    let mut t = target(&["GPT_6_LUNA"]);
    t.language = "ja";
    t.info = HashMap::from([(
        "GPT_6_LUNA".to_string(),
        json!({"isFree": true, "isAcceptingImageInput": true, "isEndOfSupport": true}),
    )]);
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    let options = &read_json(&s.claude())["modelPicker"]["options"];
    assert_eq!(options[0]["description"], "Tachyon · 無料 · 画像対応 · まもなく提供終了");
}

#[test]
fn tachyon_model_picked_while_routed_does_not_outlive_routing() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    s.router.apply(Client::ClaudeCode, &target(&["GPT_6_LUNA"])).unwrap();

    // /model saves the picked row as the default; /effort stores a per-model effort.
    let mut settings = read_json(&s.claude());
    settings["model"] = json!("tachyon/gpt-6-luna");
    settings["modelSettings"] = json!({"tachyon/gpt-6-luna": {"effortLevel": "max"}});
    put(&s.claude(), &settings.to_string());

    s.router.restore(None);
    assert_eq!(
        read_json(&s.claude()),
        json!({
            "model": "opus",
            "env": {"NO_PROXY": "localhost"},
            "modelSettings": {"tachyon/gpt-6-luna": {"effortLevel": "max"}}, // kept for next time
        })
    );
}

#[test]
fn this_pc_is_added_to_every_no_proxy_there_is() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL); // env.NO_PROXY: "localhost"
    let mut t = target(&[]);
    t.proxy.no_proxy = vec![".example.office, LOCALHOST".into(), "10.0.0.0/8 .example.office".into()];
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    let env = read_json(&s.claude())["env"].clone();
    assert_eq!(env["NO_PROXY"], "localhost,.example.office,10.0.0.0/8,127.0.0.1");
    assert_eq!(env["no_proxy"], env["NO_PROXY"]); // Claude Code reads either
    assert!(env.get("HTTPS_PROXY").is_none() && env.get("HTTP_PROXY").is_none()); // no proxy found: none told

    // An entry the user adds while routed stays; the app's address follows.
    let mut settings = read_json(&s.claude());
    settings["env"]["NO_PROXY"] = json!("localhost,.example.office,10.0.0.0/8,127.0.0.1,intranet");
    put(&s.claude(), &settings.to_string());
    t.url = crate::routing::proxy_url("192.168.1.5", 8787);
    s.router.refresh(&t, Force::NONE);
    let env = read_json(&s.claude())["env"].clone();
    assert_eq!(env["NO_PROXY"], "localhost,.example.office,10.0.0.0/8,127.0.0.1,intranet,192.168.1.5");
    assert_eq!(env["no_proxy"], env["NO_PROXY"]);

    s.router.restore(None);
    assert_eq!(read_json(&s.claude()), json!({"model": "opus", "env": {"NO_PROXY": "localhost"}}));
}

#[test]
fn claude_is_told_the_proxy_windows_finds_until_there_is_none() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    let mut t = target(&[]);
    t.proxy.proxy = Some("http://proxy01.example:8080".into());
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    let env = read_json(&s.claude())["env"].clone();
    assert_eq!(env["HTTPS_PROXY"], "http://proxy01.example:8080");
    assert_eq!(env["HTTP_PROXY"], "http://proxy01.example:8080");

    t.proxy.proxy = Some("http://127.0.0.1:7890".into()); // another network
    assert_eq!(s.router.refresh(&t, Force::NONE), [Client::ClaudeCode]);
    assert_eq!(read_json(&s.claude())["env"]["HTTPS_PROXY"], "http://127.0.0.1:7890");
    t.proxy.proxy = None; // one without a proxy
    assert_eq!(s.router.refresh(&t, Force::NONE), [Client::ClaudeCode]);
    let env = read_json(&s.claude())["env"].clone();
    assert!(env.get("HTTPS_PROXY").is_none() && env.get("HTTP_PROXY").is_none());

    t.proxy.proxy = Some("http://proxy01.example:8080".into());
    s.router.refresh(&t, Force::NONE);
    s.router.restore(None);
    assert_eq!(std::fs::read(s.claude()).unwrap(), CLAUDE_ORIGINAL.as_bytes());
}

#[test]
fn a_proxy_of_the_users_own_in_settings_json_is_left_alone() {
    let mut t = target(&[]);
    t.proxy.proxy = Some("http://proxy01.example:8080".into());
    for theirs in [
        json!({"https_proxy": "http://mine:1"}),
        json!({"HTTP_PROXY": "http://mine:1"}),
        json!({"ALL_PROXY": "socks5://mine:1"}),
        json!({"HTTPS_PROXY": "http://mine:1", "HTTP_PROXY": "http://mine:2"}),
    ] {
        let s = Scratch::new();
        put(&s.claude(), &json!({"env": theirs}).to_string());
        s.router.apply(Client::ClaudeCode, &t).unwrap();
        let env = read_json(&s.claude())["env"].clone();
        for (name, value) in theirs.as_object().unwrap() {
            assert_eq!(&env[name], value, "{theirs}");
        }
        let ours = ["HTTPS_PROXY", "HTTP_PROXY"].iter().filter(|name| env[**name] == "http://proxy01.example:8080").count();
        assert_eq!(ours, 0, "{theirs}");

        // They change it while routed: it stays theirs, also after routing.
        let mut settings = read_json(&s.claude());
        let name = theirs.as_object().unwrap().keys().next().unwrap().clone();
        settings["env"][&name] = json!("http://mine:9");
        put(&s.claude(), &settings.to_string());
        s.router.refresh(&t, Force::NONE);
        assert_eq!(read_json(&s.claude())["env"][&name], "http://mine:9", "{theirs}");
        s.router.restore(None);
        assert_eq!(read_json(&s.claude())["env"][&name], "http://mine:9", "{theirs}");
    }
}

#[test]
fn a_proxy_the_user_adds_while_routed_becomes_theirs() {
    let add_proxy = |s: &Scratch| {
        let mut settings = read_json(&s.claude());
        settings["env"]["HTTPS_PROXY"] = json!("http://mine:1");
        put(&s.claude(), &settings.to_string());
    };
    // Whether the system has a proxy (ours was written) or none (the key was not there).
    for system in [None, Some("http://proxy01.example:8080")] {
        let s = Scratch::new();
        put(&s.claude(), CLAUDE_ORIGINAL);
        let mut t = target(&[]);
        t.proxy.proxy = system.map(Into::into);
        s.router.apply(Client::ClaudeCode, &t).unwrap();
        add_proxy(&s);
        t.url = crate::routing::proxy_url("127.0.0.1", 8788);
        s.router.refresh(&t, Force::NONE);
        let env = read_json(&s.claude())["env"].clone();
        assert_eq!(env["HTTPS_PROXY"], "http://mine:1", "{system:?}");
        assert!(env.get("HTTP_PROXY").is_none(), "{system:?}"); // theirs is the proxy now: ours is taken back
        s.router.restore(None);
        assert_eq!(read_json(&s.claude()), json!({"model": "opus", "env": {"NO_PROXY": "localhost", "HTTPS_PROXY": "http://mine:1"}}), "{system:?}");
    }
    // Also when routing ends before the app looked at the file again.
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    s.router.apply(Client::ClaudeCode, &target(&[])).unwrap();
    add_proxy(&s);
    s.router.restore(None);
    assert_eq!(read_json(&s.claude()), json!({"model": "opus", "env": {"NO_PROXY": "localhost", "HTTPS_PROXY": "http://mine:1"}}));
}

#[test]
fn a_gateway_of_the_users_is_taken_over_whole_and_put_back() {
    // Their key goes with their gateway: the requests for Claude Code's own models would have
    // to go there, so every request is Tachyon's and the key would only compete with ours.
    let s = Scratch::new();
    put(&s.claude(), r#"{"env": {"ANTHROPIC_API_KEY": "sk-x", "ANTHROPIC_BASE_URL": "https://gateway.example"}}"#);
    s.router.apply(Client::ClaudeCode, &target(&[])).unwrap();
    assert!(!s.router.keeps_its_models(Client::ClaudeCode));
    let env = read_json(&s.claude())["env"].clone();
    assert!(env.get("ANTHROPIC_API_KEY").is_none());
    assert_eq!((&env["ANTHROPIC_BASE_URL"], &env["ANTHROPIC_AUTH_TOKEN"]), (&json!("http://127.0.0.1:8787"), &json!("tachyon-proxy")));
    let mut settings = read_json(&s.claude());
    settings["theme"] = json!("dark"); // forces a key-level restore
    put(&s.claude(), &settings.to_string());
    s.router.restore(None);
    assert_eq!(read_json(&s.claude()), json!({"env": {"ANTHROPIC_API_KEY": "sk-x", "ANTHROPIC_BASE_URL": "https://gateway.example"}, "theme": "dark"}));

    // A gateway in the environment, with a login: the same.
    let s = Scratch::new();
    let mut t = target(&[]);
    t.claude = ClaudeOwn { login: true, gateway: true, unsure: false };
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    assert!(!s.router.keeps_its_models(Client::ClaudeCode));
}

/// A target for a Claude Code that is logged in.
fn logged_in(models: &[&str]) -> Target {
    let mut t = target(models);
    t.claude.login = true;
    t
}

#[test]
fn a_claude_code_with_a_login_keeps_its_own_models_and_gets_tachyons_added() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    let t = logged_in(&["CLAUDE_OPUS_5_5", "GPT_6_LUNA"]);
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    assert!(s.router.keeps_its_models(Client::ClaudeCode));
    assert_eq!(
        read_json(&s.claude()),
        json!({
            // Its default model and effort are its own: neither is set.
            "model": "opus",
            "env": {
                "NO_PROXY": "localhost,127.0.0.1",
                "no_proxy": "localhost,127.0.0.1",
                "ANTHROPIC_BASE_URL": "http://127.0.0.1:8787",
                // No token of ours: its login stays the credential. Our key rides in a header.
                "ANTHROPIC_CUSTOM_HEADERS": "x-tachyon-proxy: tachyon-proxy",
            },
            "modelPicker": {"options": [
                // The family's name is not in the id: Claude Code's own Opus 5.5 keeps its window.
                {"model": "tachyon/opus-5-5", "label": "Claude Opus 5.5", "description": "Tachyon", "behavesAs": "claude-opus-5-5"},
                {"model": "tachyon/gpt-6-luna[1m]", "label": "GPT 6 Luna", "description": "Tachyon", "behavesAs": "claude-opus-4-6"},
            ]},
            "modelSettings": {
                "tachyon/opus-5-5": {"autoCompactWindow": context_window("CLAUDE_OPUS_5_5")},
                "tachyon/gpt-6-luna": {"autoCompactWindow": context_window("GPT_6_LUNA")},
            },
        })
    );
    // A new default model or effort in the app is not Claude Code's.
    let mut t = t;
    t.default_model = "GPT_6_LUNA".into();
    t.default_effort = "MAX".into();
    assert!(s.router.refresh(&t, Force { model: true, effort: true }).is_empty());
    s.router.restore(None);
    assert_eq!(std::fs::read_to_string(s.claude()).unwrap(), CLAUDE_ORIGINAL);
}

#[test]
fn a_key_or_helper_in_settings_is_a_login_too_and_stays() {
    for own in [json!({"env": {"ANTHROPIC_API_KEY": "sk-x"}}), json!({"apiKeyHelper": "get-key.sh"}), json!({"env": {"ANTHROPIC_AUTH_TOKEN": "theirs"}})] {
        let s = Scratch::new();
        put(&s.claude(), &own.to_string());
        s.router.apply(Client::ClaudeCode, &target(&[])).unwrap();
        assert!(s.router.keeps_its_models(Client::ClaudeCode), "{own}");
        let settings = read_json(&s.claude());
        assert_eq!(settings["apiKeyHelper"], own["apiKeyHelper"]);
        assert_eq!(settings["env"].get("ANTHROPIC_API_KEY"), own["env"].get("ANTHROPIC_API_KEY"));
        assert_eq!(settings["env"].get("ANTHROPIC_AUTH_TOKEN"), own["env"].get("ANTHROPIC_AUTH_TOKEN"));
        // Still theirs when the app looks again.
        assert!(s.router.refresh(&target(&[]), Force::NONE).is_empty(), "{own}");
        s.router.restore(None);
        assert_eq!(read_json(&s.claude()), own);
    }
    // The app's own key, left by a routing that was never undone, is no login.
    let s = Scratch::new();
    put(&s.claude(), r#"{"env": {"ANTHROPIC_AUTH_TOKEN": "tachyon-proxy"}}"#);
    s.router.apply(Client::ClaudeCode, &target(&[])).unwrap();
    assert!(!s.router.keeps_its_models(Client::ClaudeCode));
}

#[test]
fn the_users_own_headers_and_model_list_are_kept_with_ours() {
    let s = Scratch::new();
    let own = json!({
        "env": {"ANTHROPIC_CUSTOM_HEADERS": "X-Team: a\nx-tachyon-proxy: old"},
        "modelPicker": {"replaceBuiltInOptions": true, "options": [
            {"model": "claude-opus-5-5", "label": "Opus"},
            {"model": "tachyon/gone", "label": "left by an earlier routing"},
        ]},
    });
    put(&s.claude(), &own.to_string());
    s.router.apply(Client::ClaudeCode, &logged_in(&["GPT_6_LUNA"])).unwrap();
    let settings = read_json(&s.claude());
    assert_eq!(settings["env"]["ANTHROPIC_CUSTOM_HEADERS"], "X-Team: a\nx-tachyon-proxy: tachyon-proxy");
    assert_eq!(settings["modelPicker"]["replaceBuiltInOptions"], true);
    let rows: Vec<&str> = settings["modelPicker"]["options"].as_array().unwrap().iter().map(|row| row["model"].as_str().unwrap()).collect();
    assert_eq!(rows, ["claude-opus-5-5", "tachyon/gpt-6-luna[1m]"]);
    s.router.restore(None);
    assert_eq!(read_json(&s.claude()), own);
}

#[test]
fn headers_and_rows_added_while_routed_are_the_users() {
    let edit = |s: &Scratch| {
        let mut settings = read_json(&s.claude());
        settings["env"]["ANTHROPIC_CUSTOM_HEADERS"] = json!("X-Team: a\nx-tachyon-proxy: tachyon-proxy");
        settings["modelPicker"]["options"].as_array_mut().unwrap().push(json!({"model": "mine", "label": "Mine"}));
        put(&s.claude(), &settings.to_string());
    };
    let theirs = json!({"model": "opus", "env": {"NO_PROXY": "localhost", "ANTHROPIC_CUSTOM_HEADERS": "X-Team: a"}, "modelPicker": {"options": [{"model": "mine", "label": "Mine"}]}});
    let t = logged_in(&["GPT_6_LUNA"]);
    for refreshed in [false, true] {
        let s = Scratch::new();
        put(&s.claude(), CLAUDE_ORIGINAL);
        s.router.apply(Client::ClaudeCode, &t).unwrap();
        edit(&s);
        if refreshed {
            s.router.refresh(&t, Force::NONE);
            let settings = read_json(&s.claude());
            assert_eq!(settings["env"]["ANTHROPIC_CUSTOM_HEADERS"], "X-Team: a\nx-tachyon-proxy: tachyon-proxy");
            let rows: Vec<&str> = settings["modelPicker"]["options"].as_array().unwrap().iter().map(|row| row["model"].as_str().unwrap()).collect();
            assert_eq!(rows, ["mine", "tachyon/gpt-6-luna[1m]"]);
            assert!(s.router.refresh(&t, Force::NONE).is_empty());
        }
        s.router.restore(None);
        assert_eq!(read_json(&s.claude()), theirs, "refreshed: {refreshed}");
    }
}

#[test]
fn a_login_that_cannot_be_read_changes_nothing() {
    for login in [true, false] {
        let s = Scratch::new();
        put(&s.claude(), CLAUDE_ORIGINAL);
        let mut t = target(&["GPT_6_LUNA"]);
        t.claude.login = login;
        s.router.apply(Client::ClaudeCode, &t).unwrap();
        t.claude = ClaudeOwn { unsure: true, ..Default::default() };
        assert!(s.router.refresh(&t, Force::NONE).is_empty());
        assert_eq!(s.router.keeps_its_models(Client::ClaudeCode), login);
        t.url = "http://127.0.0.1:9999".into();
        assert_eq!(s.router.refresh(&t, Force::NONE), [Client::ClaudeCode]);
        assert_eq!(read_json(&s.claude())["env"]["ANTHROPIC_BASE_URL"], "http://127.0.0.1:9999");
        assert_eq!(s.router.keeps_its_models(Client::ClaudeCode), login);
    }
}

#[test]
fn a_login_that_comes_or_goes_routes_claude_code_anew() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    let models = ["CLAUDE_OPUS_5_5", "GPT_6_LUNA"];
    let mut t = target(&models);
    t.default_model = "GPT_6_LUNA".into();
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    let whole = read_json(&s.claude());
    assert_eq!((&whole["model"], &whole["effortLevel"], &whole["env"]["ANTHROPIC_AUTH_TOKEN"]), (&json!("tachyon/gpt-6-luna[1m]"), &json!("high"), &json!("tachyon-proxy")));
    assert!(!s.router.keeps_its_models(Client::ClaudeCode));

    // The user logs in: the next look takes our token, default model and effort out again.
    t.claude.login = true;
    assert_eq!(s.router.refresh(&t, Force::NONE), [Client::ClaudeCode]);
    assert!(s.router.keeps_its_models(Client::ClaudeCode));
    let mixed = read_json(&s.claude());
    assert_eq!(mixed["model"], "opus");
    assert!(mixed.get("effortLevel").is_none() && mixed["env"].get("ANTHROPIC_AUTH_TOKEN").is_none());
    assert_eq!(mixed["env"]["ANTHROPIC_CUSTOM_HEADERS"], "x-tachyon-proxy: tachyon-proxy");
    assert_eq!(mixed["modelPicker"]["options"][0]["model"], "tachyon/opus-5-5");
    assert!(mixed["modelSettings"].get("tachyon/claude-opus-5-5").is_none());
    assert!(s.router.refresh(&t, Force::NONE).is_empty(), "nothing to do the second time");

    // They log out: routed whole again.
    t.claude.login = false;
    assert_eq!(s.router.refresh(&t, Force::NONE), [Client::ClaudeCode]);
    assert_eq!(read_json(&s.claude()), whole);
    s.router.restore(None);
    assert_eq!(std::fs::read_to_string(s.claude()).unwrap(), CLAUDE_ORIGINAL);
    assert!(!s.state_exists());
}

#[test]
fn routing_anew_keeps_what_was_edited_meanwhile() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    let mut t = target(&["GPT_6_LUNA"]);
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    let mut settings = read_json(&s.claude());
    settings["theme"] = json!("dark");
    settings["model"] = json!("tachyon/gpt-6-luna[1m]"); // picked with /model
    put(&s.claude(), &settings.to_string());
    t.claude.login = true;
    assert_eq!(s.router.refresh(&t, Force::NONE), [Client::ClaudeCode]);
    // A row of ours they picked goes with the routing it was picked in.
    let mixed = read_json(&s.claude());
    assert_eq!((&mixed["theme"], &mixed["model"]), (&json!("dark"), &json!("opus")));
    s.router.restore(None);
    assert_eq!(read_json(&s.claude()), json!({"model": "opus", "env": {"NO_PROXY": "localhost"}, "theme": "dark"}));
}

#[test]
fn default_effort_becomes_claude_codes_effort_level_and_is_restored() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    let mut t = target(&["CLAUDE_OPUS_5_5"]);
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    assert_eq!(read_json(&s.claude())["effortLevel"], "high");

    t.default_effort = "LIGHT".into();
    assert_eq!(s.router.refresh(&t, Force::NONE), [Client::ClaudeCode]); // still ours: follows
    assert_eq!(read_json(&s.claude())["effortLevel"], "low");
    t.default_effort = "MAX".into();
    s.router.refresh(&t, Force::EFFORT);
    assert_eq!(read_json(&s.claude())["effortLevel"], "xhigh"); // Claude Code keeps at most xhigh

    s.router.restore(None);
    assert_eq!(std::fs::read(s.claude()).unwrap(), CLAUDE_ORIGINAL.as_bytes());
}

#[test]
fn effort_level_saved_with_slash_effort_is_kept() {
    let s = Scratch::new();
    put(&s.claude(), r#"{"effortLevel": "medium", "env": {"NO_PROXY": "localhost"}}"#);
    let mut t = target(&["CLAUDE_OPUS_5_5"]);
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    assert_eq!(read_json(&s.claude())["effortLevel"], "high");

    // /effort low in a session while routed.
    let mut settings = read_json(&s.claude());
    settings["effortLevel"] = json!("low");
    put(&s.claude(), &settings.to_string());

    t.default_effort = "VERY_HIGH".into();
    s.router.refresh(&t, Force::NONE);
    assert_eq!(read_json(&s.claude())["effortLevel"], "low"); // not ours to change
    s.router.restore(None);
    assert_eq!(read_json(&s.claude())["effortLevel"], "low"); // their pick survives

    // Untouched while routed: the user's own level comes back.
    put(&s.claude(), r#"{"effortLevel": "medium"}"#);
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    let mut settings = read_json(&s.claude());
    settings["theme"] = json!("dark"); // some other edit: key-level restore
    put(&s.claude(), &settings.to_string());
    s.router.restore(None);
    assert_eq!(read_json(&s.claude()), json!({"effortLevel": "medium", "theme": "dark"}));
}

#[test]
fn default_model_becomes_claude_codes_default_and_is_restored() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    let mut t = target(&["CLAUDE_OPUS_5_5", "GPT_6_LUNA"]);
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    assert_eq!(read_json(&s.claude())["model"], "opus"); // latest Opus: Claude Code's own default

    t.default_model = "GPT_6_LUNA".into();
    assert_eq!(s.router.refresh(&t, Force::NONE), Vec::<Client>::new()); // not ours to change
    assert_eq!(s.router.refresh(&t, Force::MODEL), [Client::ClaudeCode]);
    assert_eq!(read_json(&s.claude())["model"], "tachyon/gpt-6-luna[1m]"); // its /model row

    t.default_model = "latest:CLAUDE_OPUS".into();
    s.router.refresh(&t, Force::MODEL);
    assert_eq!(read_json(&s.claude())["model"], "opus");
    s.router.restore(None);
    assert_eq!(std::fs::read(s.claude()).unwrap(), CLAUDE_ORIGINAL.as_bytes());
}

#[test]
fn the_out_of_the_box_default_model_reaches_claude_code() {
    let s = Scratch::new();
    put(&s.claude(), CLAUDE_ORIGINAL);
    let mut t = target(&["CLAUDE_OPUS_5_5", "CLAUDE_SONNET_5_5"]);
    t.default_model = crate::config::Config::default().models.default;
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    assert_eq!(read_json(&s.claude())["model"], "tachyon/claude-sonnet-5-5");
}

#[test]
fn default_model_follows_new_versions_but_not_over_a_pick() {
    let s = Scratch::new();
    let mut t = target(&["CLAUDE_SONNET_5_5"]);
    t.default_model = "latest:CLAUDE_SONNET".into();
    s.router.apply(Client::ClaudeCode, &t).unwrap();
    assert_eq!(read_json(&s.claude())["model"], "tachyon/claude-sonnet-5-5");

    t.models.push("CLAUDE_SONNET_6".into());
    s.router.refresh(&t, Force::NONE);
    assert_eq!(read_json(&s.claude())["model"], "tachyon/claude-sonnet-6");

    // /model in a session saves the picked row; the periodic refresh leaves it alone.
    let mut settings = read_json(&s.claude());
    settings["model"] = json!("tachyon/claude-sonnet-5-5");
    put(&s.claude(), &settings.to_string());
    t.models.push("CLAUDE_SONNET_7".into());
    s.router.refresh(&t, Force::NONE);
    assert_eq!(read_json(&s.claude())["model"], "tachyon/claude-sonnet-5-5");

    s.router.restore(None);
    assert!(!s.claude().exists() || read_json(&s.claude()).get("model").is_none());
}

#[test]
fn prices_are_whole_yen() {
    for (x, expected) in [(4.0, "4"), (2.6, "3"), (1.25, "1"), (0.5, "1"), (2.5, "3"), (0.1, "<1"), (123456.0, "123456"), (0.0, "0")] {
        assert_eq!(price_text(x), expected, "{x}");
    }
}
