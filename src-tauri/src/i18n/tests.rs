use super::*;

fn hint(kind: &str, index: usize) -> &'static str {
    ERRORS.iter().find(|(k, _)| *k == kind).unwrap().1[index]
}

#[test]
fn every_text_has_every_language() {
    for (key, texts) in MESSAGES {
        assert!(texts.iter().all(|t| !t.is_empty()), "{key}");
    }
    for (kind, texts) in ERRORS {
        assert!(texts.iter().all(|t| !t.is_empty()), "{kind}");
    }
    for code in CREDIT_CODES {
        let key = format!("notify.credits.{code}");
        assert!(MESSAGES.iter().any(|(k, _)| *k == key), "{key}");
    }
}

#[test]
fn t_picks_the_language_and_fills_parameters() {
    assert_eq!(t("model.free", Some("ja"), &[]), "無料");
    assert_eq!(t("model.free", Some("zh"), &[]), "免费");
    assert_eq!(t("model.price", Some("zh"), &[("price", "4")]), "4 日元/千 token");
    assert_eq!(t("model.price", Some("en"), &[]), "{price} yen/1K tokens");
    assert_eq!(fill("{a}-{b}-{a}", &[("a", "1"), ("b", "{a}")]), "1-{a}-1");
}

#[test]
fn errors_follow_the_ui_language() {
    let expired = TachyonError::auth_expired(crate::problem::Problem::new("login.closed"));
    let ja = localize(&expired, "ja");
    assert!(ja.starts_with("Tachyon にログインできませんでした。"), "{ja}");
    assert!(ja.contains(&expired.message));
    assert!(localize(&expired, "zh").starts_with("无法登录 Tachyon。"));
    assert_eq!(localize(&expired, "en"), expired.message);
    let key = TachyonError { status: 401, message: "invalid proxy api key".into(), kind: Some(ErrorKind::ProxyKey), problem: None };
    assert!(localize(&key, "zh").starts_with("代理的 API 密钥不正确"));
    assert_eq!(localize(&key, "en"), "invalid proxy api key");
}

#[test]
fn prompt_too_long_keeps_anthropics_wording() {
    let error = TachyonError::too_long(460_000, 445_000);
    for lang in ["ja", "zh", "en"] {
        assert_eq!(localize(&error, lang), "prompt is too long: 460000 tokens > 445000 maximum");
    }
}

#[test]
fn error_kinds() {
    let unreachable = TachyonError {
        status: 502,
        message: "cannot reach Tachyon (ProxyError: 407)".into(),
        kind: Some(ErrorKind::Unreachable),
        problem: None,
    };
    let cases = [
        (TachyonError::new(403, "Forbidden (errorCode=CREDIT_EXHAUSTED)"), "credits"),
        (TachyonError::new(403, "errorCode=USER_USAGE_LIMIT_EXCEEDED"), "usage_limit"),
        (TachyonError::new(403, "errorCode=WORKSPACE_USAGE_LIMIT_EXCEEDED"), "usage_limit"),
        (TachyonError::new(403, "errorCode=SUBSCRIPTION_NOT_FOUND"), "rejected"),
        (TachyonError::new(429, "slow down"), "rate_limit"),
        (TachyonError::new(502, "Tachyon closed the stream without sending anything"), "server"),
        (unreachable, "unreachable"),
        (TachyonError::new(422, "Failed to create chat message"), "rejected"),
        (TachyonError::new(401, "Unauthorized"), "auth"),
        (TachyonError::signed_out(), "signed_out"),
    ];
    for (error, kind) in cases {
        assert!(localize(&error, "ja").starts_with(hint(kind, 0)), "{}", error.message);
    }
    let slow = localize(&TachyonError::new(429, "slow down"), "zh");
    assert_eq!(slow, "请求 Tachyon 过于频繁，请稍后重试。（详情：slow down）");
}

#[test]
fn ui_language_settings() {
    assert_eq!(resolve_ui_language("zh"), "zh");
    assert_eq!(resolve_ui_language("auto"), system_language());
    assert_eq!(language_of_locale("ja-JP"), "ja");
    assert_eq!(language_of_locale("zh-Hans-CN"), "zh");
    assert_eq!(language_of_locale("zh_TW"), "zh");
    assert_eq!(language_of_locale("en-US"), "en");
    assert_eq!(language_of_locale("fr-FR"), "en");
    assert_eq!(language_of_locale(""), "en");
}
