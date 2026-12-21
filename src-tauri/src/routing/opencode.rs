//! OpenCode's global config: a Tachyon provider with every chat model, and the default model.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::{env_dir, Target};
use crate::catalog::{context_window, resolve_default, supported_efforts};

/// OpenCode's id for the provider ("tachyon/<model>").
const PROVIDER_ID: &str = "tachyon";
/// OpenCode compacts at limit.context - limit.output; the context is catalog::context_window.
const OPENCODE_OUTPUT_LIMIT: u64 = 32_000;

const OPENCODE_FILES: [&str; 3] = ["opencode.jsonc", "opencode.json", "config.json"];

/// $XDG_CONFIG_HOME, or ~/.config (on macOS and Windows too).
pub(crate) fn xdg_config_home() -> Option<PathBuf> {
    env_dir("XDG_CONFIG_HOME").or_else(|| Some(std::env::home_dir()?.join(".config")))
}

/// OpenCode's config folder: opencode/ in the XDG config folder.
pub(super) fn opencode_config_dir() -> Option<PathBuf> {
    Some(xdg_config_home()?.join("opencode"))
}

/// The config file OpenCode already has, else opencode.jsonc.
pub(super) fn opencode_config_in(dir: &Path) -> PathBuf {
    OPENCODE_FILES
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.exists())
        .unwrap_or_else(|| dir.join(OPENCODE_FILES[0]))
}

/// The keys routing sets in the config file: the provider and the default model.
pub(super) fn keys(target: &Target) -> Vec<(String, Value)> {
    let default = resolve_default(&target.default_model, &target.models);
    vec![
        (format!("providers.{PROVIDER_ID}"), opencode_provider(&target.url, &target.key, &target.models)),
        ("model".into(), json!(format!("{PROVIDER_ID}/{default}"))),
    ]
}

/// OpenCode v2 provider entry; each supported effort becomes a variant (model#max).
fn opencode_provider(url: &str, key: &str, models: &[String]) -> Value {
    let entries: Map<String, Value> = models
        .iter()
        .map(|m| {
            let variants: Vec<Value> = supported_efforts(m)
                .iter()
                .map(|e| json!({"id": e.to_lowercase(), "body": {"tachyon_effort": e}}))
                .collect();
            let context = context_window(m);
            // A small window (o3) would leave OpenCode next to no room under the usual output limit.
            let output = OPENCODE_OUTPUT_LIMIT.min(context / 4);
            let model = json!({
                "name": format!("{m} (Tachyon)"),
                "limit": {"context": context, "output": output},
                "variants": variants,
            });
            (m.clone(), model)
        })
        .collect();
    json!({
        "name": "Tachyon",
        "package": "aisdk:@ai-sdk/anthropic",
        "settings": {"baseURL": format!("{url}/v1"), "apiKey": key},
        // OpenCode asks for no thinking by itself, and the proxy shows it only when asked.
        "body": {"thinking": {"type": "adaptive"}},
        "models": entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::test_support::*;

    #[ignore = "needs the measured model data the open-source edition leaves out"]
    #[test]
    fn each_model_gets_its_own_window() {
        let provider = opencode_provider("http://x", "k", &["CLAUDE_OPUS_5_5".into(), "OPENAI_O3".into()]);
        assert_eq!(provider["models"]["CLAUDE_OPUS_5_5"]["limit"], json!({"context": 495_000, "output": 32_000}));
        assert_eq!(provider["models"]["OPENAI_O3"]["limit"], json!({"context": 45_000, "output": 11_250}));
    }

    #[test]
    fn every_request_asks_for_thinking() {
        let provider = opencode_provider("http://x", "k", &["CLAUDE_OPUS_5_5".into()]);
        assert_eq!(provider["body"], json!({"thinking": {"type": "adaptive"}}));
    }

    #[test]
    fn opencode_uses_the_config_file_it_already_has() {
        let s = Scratch::new();
        assert!(s.opencode().ends_with("opencode.jsonc"));
        put(&s.dir.join("opencode").join("opencode.json"), "{}");
        assert!(s.opencode().ends_with("opencode.json"));
    }
}
