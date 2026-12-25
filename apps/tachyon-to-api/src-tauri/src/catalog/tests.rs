use super::*;
use crate::config::{default_aliases, default_budget_thresholds};
use serde_json::json;

fn strings(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

fn resolve(name: &str) -> String {
    resolve_model(name, &strings(&FALLBACK_CHAT_MODELS), &default_aliases(), "CLAUDE_SONNET_5_5").0
}

#[test]
fn claude_names_map_by_family_to_latest() {
    assert_eq!(resolve("claude-opus-5-5"), "CLAUDE_OPUS_5_5");
    assert_eq!(resolve("claude-opus-5"), "CLAUDE_OPUS_5_5");
    assert_eq!(resolve("claude-opus-4-8-20260101"), "CLAUDE_OPUS_5_5");
    assert_eq!(resolve("claude-sonnet-5[1m]"), "CLAUDE_SONNET_5_5");
    assert_eq!(resolve("claude-haiku-4-5"), "CLAUDE_HAIKU_5_5");
}

#[test]
fn claude_rows_without_the_family_name_are_that_model() {
    // Claude Code's /model rows where it keeps its own models (routing/claude.rs picker_key).
    assert_eq!(resolve("tachyon/opus-5"), "CLAUDE_OPUS_5");
    assert_eq!(resolve("tachyon/sonnet-5-5"), "CLAUDE_SONNET_5_5");
    assert_eq!(resolve("tachyon/claude-opus-5"), "CLAUDE_OPUS_5"); // and the rows with it
}

#[test]
fn tachyon_ids_pass_through() {
    assert_eq!(resolve("CLAUDE_OPUS_5"), "CLAUDE_OPUS_5");
    assert_eq!(resolve("gemini-4-argon"), "GEMINI_4_ARGON");
    assert_eq!(resolve("tachyon/gpt-6.1-sol"), "GPT_6_1_SOL");
    // Claude Code /model rows: the prefix keeps them out of the family aliases.
    assert_eq!(resolve("tachyon/claude-opus-5"), "CLAUDE_OPUS_5");
    // Claude Code drops the [1m] of a row before sending, but other clients may not.
    assert_eq!(resolve("tachyon/gpt-6-luna[1m]"), "GPT_6_LUNA");
}

#[ignore = "needs the measured model data the open-source edition leaves out"]
#[test]
fn context_windows_leave_room_below_the_capacity() {
    assert_eq!(capacity_bytes("CLAUDE_OPUS_5_5"), 2_200_000);
    assert_eq!(context_window("CLAUDE_OPUS_5_5"), 495_000);
    assert_eq!(context_window("CLAUDE_SONNET_5_5"), 400_000);
    assert_eq!(context_window("OPENAI_O3"), 45_000);
    assert_eq!(capacity_bytes("SOME_NEW_MODEL"), data::builtin().default_capacity);
    assert!(!usable("GPT_O4_MINI"));
}

#[test]
fn display_names() {
    assert_eq!(display_name("CLAUDE_OPUS_5_5"), "Claude Opus 5.5");
    assert_eq!(display_name("GPT_5_6_LUNA"), "GPT 5.6 Luna");
    assert_eq!(display_name("GPT_O4_MINI"), "GPT o4 Mini");
    assert_eq!(display_name("OPENAI_O3"), "OpenAI o3");
    assert_eq!(display_name("GEMINI_3_1_FLASH_LITE"), "Gemini 3.1 Flash Lite");
}

#[test]
fn unknown_model_uses_default() {
    assert_eq!(resolve("gpt-4o"), "CLAUDE_SONNET_5_5");
}

const FUTURE: [&str; 6] = [
    "CLAUDE_OPUS_5", "CLAUDE_OPUS_6", "CLAUDE_OPUS_5_5", "CLAUDE_OPUS_6_THINKING",
    "CLAUDE_SONNET_5_5", "GPT_6_LUNA",
];

#[test]
fn latest_in_family_compares_versions_numerically() {
    let future = strings(&FUTURE);
    assert_eq!(latest_in_family("CLAUDE_OPUS", &future).as_deref(), Some("CLAUDE_OPUS_6"));
    assert_eq!(
        latest_in_family("claude_opus", &strings(&["CLAUDE_OPUS_4_8", "CLAUDE_OPUS_5"])).as_deref(),
        Some("CLAUDE_OPUS_5")
    );
    assert_eq!(
        latest_in_family("CLAUDE_OPUS", &strings(&["CLAUDE_OPUS_5", "CLAUDE_OPUS_5_5"])).as_deref(),
        Some("CLAUDE_OPUS_5_5")
    );
    assert_eq!(latest_in_family("CLAUDE_HAIKU", &future), None);
}

#[test]
fn family_aliases_and_default_follow_the_live_list() {
    let future = strings(&FUTURE);
    let r = |name: &str| resolve_model(name, &future, &default_aliases(), "latest:CLAUDE_OPUS").0;
    assert_eq!(r("claude-opus-5-5"), "CLAUDE_OPUS_6");
    assert_eq!(r("claude-sonnet-4-6"), "CLAUDE_SONNET_5_5");
    assert_eq!(r("claude-haiku-5-5"), "CLAUDE_OPUS_6"); // no Haiku right now -> default
    assert_eq!(r("CLAUDE_OPUS_5"), "CLAUDE_OPUS_5"); // explicit Tachyon id still passes through
    assert_eq!(r("gpt-4o"), "CLAUDE_OPUS_6");
}

#[test]
fn default_without_family_falls_back_to_first_available() {
    assert_eq!(
        resolve_default("latest:CLAUDE_OPUS", &strings(&["GPT_6_LUNA", "GEMINI_4_ARGON"])),
        "GPT_6_LUNA"
    );
    assert_eq!(resolve_default("CLAUDE_SONNET_5_5", &strings(&["GPT_6_LUNA"])), "CLAUDE_SONNET_5_5");
}

#[test]
fn lower_efforts() {
    assert_eq!(lower_effort(Some("MAX")), Some("VERY_HIGH"));
    assert_eq!(lower_effort(Some("LIGHT")), None);
    assert_eq!(lower_effort(None), None);
}

#[test]
fn effort_suffix() {
    assert_eq!(split_effort_suffix("claude-opus-5-5:max"), ("claude-opus-5-5", Some("MAX")));
    assert_eq!(split_effort_suffix("GEMINI_4_ARGON@light"), ("GEMINI_4_ARGON", Some("LIGHT")));
    assert_eq!(split_effort_suffix("claude-opus-5-5"), ("claude-opus-5-5", None));
}

#[test]
fn snap_rounds_to_supported_tier() {
    assert_eq!(snap_effort("GEMINI_4_ARGON", "HIGH", "up"), Some("MAX"));
    assert_eq!(snap_effort("GEMINI_4_ARGON", "HIGH", "down"), Some("MEDIUM"));
    assert_eq!(snap_effort("GPT_5_5", "VERY_HIGH", "up"), Some("MAX"));
    assert_eq!(snap_effort("CLAUDE_OPUS_5_5", "VERY_HIGH", "up"), Some("VERY_HIGH"));
    assert_eq!(snap_effort("GPT_4_OMNI", "HIGH", "up"), None);
}

fn effort(body: Value, suffix: Option<&str>) -> String {
    resolve_effort(&body, suffix, "MEDIUM", &default_budget_thresholds()).0
}

#[test]
fn effort_sources_in_priority_order() {
    assert_eq!(effort(json!({"output_config": {"effort": "high"}}), Some("LIGHT")), "LIGHT");
    assert_eq!(effort(json!({"tachyon_effort": "MAX", "output_config": {"effort": "low"}}), None), "MAX");
    assert_eq!(effort(json!({"output_config": {"effort": "xhigh"}}), None), "VERY_HIGH");
    assert_eq!(effort(json!({"reasoning_effort": "minimal"}), None), "LIGHT");
    assert_eq!(effort(json!({"thinking": {"type": "enabled", "budget_tokens": 1024}}), None), "LIGHT");
    assert_eq!(effort(json!({"thinking": {"type": "enabled", "budget_tokens": 16000}}), None), "HIGH");
    assert_eq!(effort(json!({"thinking": {"type": "enabled", "budget_tokens": 31999}}), None), "MAX");
    assert_eq!(effort(json!({"thinking": {"type": "disabled"}}), None), "MEDIUM");
    assert_eq!(effort(json!({}), None), "MEDIUM");
}

#[test]
fn fnmatch_like_python() {
    assert!(fnmatch("claude-opus-5", "claude-opus-*"));
    assert!(fnmatch("claude-sonnet-5[1m]", "claude-sonnet-*"));
    assert!(!fnmatch("claude-opus", "claude-opus-*"));
    assert!(fnmatch("a1", "a?"));
    assert!(fnmatch("b", "[a-c]"));
    assert!(!fnmatch("b", "[!a-c]"));
    assert!(fnmatch("[x", "[x"));
}
