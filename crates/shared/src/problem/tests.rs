use super::*;

fn placeholders(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Regex::new(r"\{(\w+)\}").unwrap().captures_iter(text).map(|c| c[1].to_string()).collect();
    names.sort();
    names
}

#[test]
fn every_sentence_has_every_language_with_the_same_placeholders() {
    for (key, texts) in TABLE.problems.iter().chain(TABLE.causes.iter()) {
        if key == "error" {
            continue; // Problem::error: no sentence of its own
        }
        assert!(!texts.en.is_empty() && !texts.ja.is_empty() && !texts.zh.is_empty(), "{key}");
        assert_eq!(placeholders(&texts.ja), placeholders(&texts.en), "{key} (ja)");
        assert_eq!(placeholders(&texts.zh), placeholders(&texts.en), "{key} (zh)");
    }
}

/// Every key the code names is in problems.json (the ones made from Tachyon's error kinds too).
#[test]
fn every_key_used_is_in_the_table() {
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let used = Regex::new(r#"Problem::new\("([\w.]+)"\)"#).unwrap();
    let mut files = vec![repository.join("apps"), repository.join("crates")];
    let mut seen = 0;
    while let Some(path) = files.pop() {
        if path.ends_with("node_modules") {
            continue;
        }
        if path.is_dir() {
            files.extend(std::fs::read_dir(&path).unwrap().flatten().map(|e| e.path()));
        } else if path.extension().is_some_and(|x| x == "rs") {
            let text = std::fs::read_to_string(&path).unwrap();
            for key in used.captures_iter(&text) {
                assert!(TABLE.problems.contains_key(&key[1]), "{} in {}", &key[1], path.display());
                seen += 1;
            }
        }
    }
    assert!(seen > 100, "{seen}");
    for kind in ["auth", "signed_out", "proxy_key", "unreachable", "credits", "usage_limit", "rate_limit", "server", "rejected"] {
        assert!(TABLE.problems.contains_key(&format!("tachyon.{kind}")), "{kind}");
    }
    let kinds = Regex::new(r#"=> "(\w+)",?"#).unwrap();
    for kind in kinds.captures_iter(include_str!("../problem.rs")) {
        assert!(TABLE.causes.contains_key(&kind[1]), "cause {}", &kind[1]);
    }
}

#[test]
fn a_problem_is_worded_in_each_language() {
    let problem = Problem::new("file.write").arg("path", "C:\\a.json").because("something odd");
    assert_eq!(problem.text("en"), "cannot write C:\\a.json (something odd)");
    assert_eq!(problem.text("ja"), "C:\\a.json に書き込めません（詳細：something odd）");
    assert_eq!(problem.text("zh"), "无法写入 C:\\a.json（详情：something odd）");
    assert_eq!(problem.text("fr"), problem.text("en"));

    // A common cause is worded by the app; the log keeps the system's own text.
    let denied = Problem::new("file.write").arg("path", "a").because(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
    assert_eq!(denied.text("zh"), "无法写入 a（没有访问权限）");
    assert_eq!(denied.text("en"), "cannot write a (access denied)");
    assert_eq!(denied.to_string(), "cannot write a (permission denied)");

    let nested = Problem::new("routing.client").arg("client", "Claude Code").within(problem.clone());
    assert_eq!(nested.text("zh"), "无法让 Claude Code 走代理：无法写入 C:\\a.json（详情：something odd）");
    assert_eq!(nested.text("en"), "cannot route Claude Code: cannot write C:\\a.json (something odd)");

    assert_eq!(Problem::error("timed out").text("ja"), "タイムアウトしました");
    assert_eq!(Problem::error("odd").text("ja"), "odd");

    let both = Problem::all(vec![
        Problem::new("update.source").arg("source", "Bitbucket").within(Problem::error("operation timed out")),
        Problem::new("update.source").arg("source", "GitHub").within(Problem::error("odd")),
    ])
    .unwrap();
    assert_eq!(both.text("zh"), "Bitbucket：超时；GitHub：odd");
    assert_eq!(both.to_string(), "Bitbucket: operation timed out; GitHub: odd");
    assert_eq!(Problem::all(Vec::new()), None);

    // Where the page says it already, only why.
    let unreached = Problem::new("knowledge.unreachable").arg("service", "Jira").because("operation timed out");
    assert_eq!(unreached.clone().beyond("knowledge.unreachable").text("zh"), "超时");
    assert_eq!(unreached.clone().beyond("other").text("zh"), "无法连接 Jira（超时）");
    let auth = Problem::new("tachyon.auth").within(Problem::new("login.closed"));
    assert_eq!(auth.beyond("tachyon.auth"), Problem::new("login.closed"));
}

#[test]
fn common_errors_are_recognized() {
    assert_eq!(classify("error sending request: client error (Connect): dns error: failed to lookup address information"), Some("dns"));
    assert_eq!(classify("error sending request: operation timed out"), Some("timeout"));
    assert_eq!(classify("invalid peer certificate: UnknownIssuer"), Some("certificate"));
    assert_eq!(classify("client error (Connect): proxy authorization required: connection closed"), Some("proxy_auth"));
    assert_eq!(classify("Permission denied"), Some("denied"));
    assert_eq!(classify("something else"), None);
    #[cfg(windows)]
    {
        // Worded in the OS language; the code is what counts.
        assert_eq!(classify("アクセスが拒否されました。 (os error 5)"), Some("denied"));
        assert_eq!(classify("ネットワーク パスが見つかりません。 (os error 53)"), Some("network_path"));
        assert_eq!(classify("(os error 10061)"), Some("refused"));
    }
    #[cfg(not(windows))]
    {
        assert_eq!(classify("Address already in use (os error 48)"), Some("addr_in_use"));
        assert_eq!(classify("Connection refused (os error 61)"), Some("refused"));
    }
}

#[test]
fn a_problem_goes_to_the_window_and_back() {
    let problem = Problem::new("routing.client").arg("client", "OpenCode").within(Problem::error("timed out"));
    let json = serde_json::to_value(&problem).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "key": "routing.client",
            "args": {"client": "OpenCode"},
            "cause": {"type": "problem", "problem": {"key": "error", "cause": {"type": "error", "kind": "timeout", "text": "timed out"}}}
        })
    );
    assert_eq!(serde_json::from_value::<Problem>(json).unwrap(), problem);
}
