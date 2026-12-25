//! The language of what the app shows to people: Japanese, Chinese or English. It follows the OS
//! display language unless the settings fix one ([ui] language).

use std::sync::Mutex;

static UI_LANGUAGE: Mutex<Option<&'static str>> = Mutex::new(None);

/// "auto" (the OS display language) or "ja", "zh", "en".
pub fn set_ui_language(value: &str) {
    *UI_LANGUAGE.lock().unwrap_or_else(|e| e.into_inner()) = Some(resolve_ui_language(value));
}

pub fn ui_language() -> &'static str {
    UI_LANGUAGE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(system_language)
}

fn resolve_ui_language(value: &str) -> &'static str {
    match value {
        "ja" => "ja",
        "zh" => "zh",
        "en" => "en",
        _ => system_language(),
    }
}

pub fn system_language() -> &'static str {
    language_of_locale(&sys_locale::get_locale().unwrap_or_default())
}

/// "ja-JP" -> "ja", "zh-Hans-CN" -> "zh", anything else -> "en".
fn language_of_locale(locale: &str) -> &'static str {
    let primary = locale.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
    match primary.as_str() {
        "ja" => "ja",
        "zh" => "zh",
        _ => "en",
    }
}

/// `{name}` in `template` is replaced by the parameter of that name.
pub fn fill(template: &str, params: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let Some(len) = rest[start..].find('}') else { break };
        let name = &rest[start + 1..start + len];
        out.push_str(&rest[..start]);
        match params.iter().find(|(n, _)| *n == name) {
            Some((_, value)) => out.push_str(value),
            None => out.push_str(&rest[start..=start + len]),
        }
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
