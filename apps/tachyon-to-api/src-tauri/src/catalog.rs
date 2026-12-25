//! Tachyon model ids, reasoning-effort tiers, capacities, and client -> Tachyon resolution.
//! Per-model facts (capacity, tiers, unusable models) come from catalog/models.json, see data.rs.

pub mod data;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const EFFORTS: [&str; 5] = ["LIGHT", "MEDIUM", "HIGH", "VERY_HIGH", "MAX"];

/// Words clients use for effort (Anthropic output_config.effort, OpenAI reasoning_effort,
/// model-name suffixes) -> Tachyon effort.
const EFFORT_WORDS: [(&str, &str); 9] = [
    ("minimal", "LIGHT"),
    ("low", "LIGHT"),
    ("light", "LIGHT"),
    ("medium", "MEDIUM"),
    ("high", "HIGH"),
    ("xhigh", "VERY_HIGH"),
    ("very_high", "VERY_HIGH"),
    ("veryhigh", "VERY_HIGH"),
    ("max", "MAX"),
];

/// Used until the live /models list has been fetched.
pub const FALLBACK_CHAT_MODELS: [&str; 13] = [
    "CLAUDE_OPUS_5_5", "CLAUDE_SONNET_5_5", "CLAUDE_HAIKU_5_5", "CLAUDE_OPUS_5",
    "CLAUDE_SONNET_5", "GPT_6_1_SOL", "GPT_6_LUNA", "GPT_5_6_TERRA", "GPT_5_6_LUNA",
    "OPENAI_O3", "GPT_O4_MINI", "GEMINI_4_ARGON", "GEMINI_3_8_FLASH",
];

/// How much of one message Tachyon passes to the model, in UTF-8 bytes of the prompt we send.
/// Past it Tachyon does not fail: it keeps ~20 KB of the head and tail, swaps the rest for
/// `<omitted_text … 容量超過のため中略 …>` (at best a model-written summary) and answers anyway.
/// Measured values (the largest size seen intact; the real limits sit a little higher) are in
/// catalog/models.json, see data.rs.
pub fn capacity_bytes(model: &str) -> usize {
    data::current().capacity(model).bytes
}

/// A model's price in credits per 1000 tokens, from Tachyon's record of it: what the model writes
/// (what it reads costs less, and less again from the cache). `pricePerThousandTokens` is what
/// Tachyon called the same price until December 2026.
pub fn price(record: &serde_json::Value) -> Option<f64> {
    record["pricing"]["outputCreditPerThousandTokens"].as_f64().or_else(|| record["pricePerThousandTokens"].as_f64())
}

/// The context window clients are told for `model` (see window_for).
pub fn context_window(model: &str) -> u64 {
    window_for(capacity_bytes(model))
}

/// The window for a capacity, in the proxy's tokens (bytes / 4, see prompt::estimate_tokens):
/// 90% of it, so a compaction request and a turn's tool results still fit under it.
pub fn window_for(capacity: usize) -> u64 {
    (capacity as u64 * 9 / 10 / 4) / 1000 * 1000
}

/// False for a model catalog/models.json marks unusable: left out of the clients' lists.
pub fn usable(model: &str) -> bool {
    data::current().usable(model)
}

const LATEST_PREFIX: &str = "latest:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelAlias {
    pub pattern: String,
    pub target: String,
}

impl ModelAlias {
    pub fn new(pattern: &str, target: &str) -> Self {
        Self { pattern: pattern.into(), target: target.into() }
    }
}

/// Efforts the web UI offers for a model (catalog/models.json, copied from the web client's
/// effort table); unknown models get every tier.
pub fn supported_efforts(model: &str) -> Vec<&'static str> {
    data::current().efforts(model)
}

fn rank(effort: &str) -> Option<usize> {
    EFFORTS.iter().position(|e| *e == effort)
}

/// The tier word for a client effort word ("xhigh" -> "VERY_HIGH"), case-insensitive.
pub fn effort_word(word: &str) -> Option<&'static str> {
    let word = word.to_ascii_lowercase();
    EFFORT_WORDS.iter().find(|(w, _)| *w == word).map(|(_, e)| *e)
}

/// The next tier down; None below LIGHT (send no effort at all).
pub fn lower_effort(effort: Option<&str>) -> Option<&'static str> {
    let rank = rank(effort?)?;
    rank.checked_sub(1).map(|r| EFFORTS[r])
}

/// Move an effort onto the nearest tier the model supports (None = model has no effort).
pub fn snap_effort(model: &str, effort: &str, rounding: &str) -> Option<&'static str> {
    let options = supported_efforts(model);
    let first = *options.first()?;
    let rank = rank(effort).unwrap_or(0);
    let rank_of = |e: &&str| self::rank(e).unwrap_or(0);
    if rounding == "down" {
        Some(options.iter().rev().find(|e| rank_of(e) <= rank).copied().unwrap_or(first))
    } else {
        Some(options.iter().find(|e| rank_of(e) >= rank).copied().unwrap_or(options[options.len() - 1]))
    }
}

/// "claude-opus-5-5:max" -> ("claude-opus-5-5", Some("MAX")).
pub fn split_effort_suffix(name: &str) -> (&str, Option<&'static str>) {
    if let Some(at) = name.rfind([':', '@']) && let Some(effort) = effort_word(&name[at + 1..]) {
        return (&name[..at], Some(effort));
    }
    (name, None)
}

/// "tachyon/gemini-4-argon" -> "GEMINI_4_ARGON"; a context-size tag ("[1m]") is dropped.
pub fn normalize_model_id(name: &str) -> String {
    let name = name.trim();
    let name = name.rsplit('/').next().unwrap_or(name);
    let name = name.split('[').next().unwrap_or(name);
    let mut out = String::new();
    let mut gap = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            if gap && !out.is_empty() {
                out.push('_');
            }
            gap = false;
            out.push(c.to_ascii_uppercase());
        } else {
            gap = true;
        }
    }
    out
}

/// "CLAUDE_OPUS_5_5" -> "Claude Opus 5.5", "GPT_O4_MINI" -> "GPT o4 Mini".
pub fn display_name(model: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut version: Vec<&str> = Vec::new();
    for part in model.split('_').chain(std::iter::once("")) {
        if !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) {
            version.push(part);
            continue;
        }
        if !version.is_empty() {
            words.push(version.join("."));
            version.clear();
        }
        match part {
            "" => {}
            "GPT" => words.push("GPT".into()),
            "OPENAI" => words.push("OpenAI".into()),
            // OpenAI's o3, o4
            p if p.len() > 1 && p.starts_with('O') && p[1..].bytes().all(|b| b.is_ascii_digit()) => {
                words.push(p.to_ascii_lowercase())
            }
            p => {
                let lower = p.to_lowercase();
                let mut chars = lower.chars();
                let first = chars.next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default();
                words.push(first + chars.as_str());
            }
        }
    }
    words.join(" ")
}

/// Highest-versioned model named FAMILY_<digits>[_<digits>...], e.g. CLAUDE_OPUS -> CLAUDE_OPUS_5_5.
pub fn latest_in_family(family: &str, known: &[String]) -> Option<String> {
    let prefix = format!("{}_", family.trim().to_ascii_uppercase().trim_end_matches('_'));
    let mut best: Option<(Vec<u64>, &String)> = None;
    for model in known {
        let Some(rest) = model.strip_prefix(&prefix) else { continue };
        // Skips e.g. a *_THINKING variant.
        let Ok(version) = rest.split('_').map(str::parse::<u64>).collect::<Result<Vec<_>, _>>() else {
            continue;
        };
        if best.as_ref().is_none_or(|(b, _)| version > *b) {
            best = Some((version, model));
        }
    }
    best.map(|(_, model)| model.clone())
}

/// A concrete model id, or "latest:FAMILY" resolved against the live model list.
pub fn resolve_target(target: &str, known: &[String]) -> Option<String> {
    match target.get(..LATEST_PREFIX.len()) {
        Some(head) if head.eq_ignore_ascii_case(LATEST_PREFIX) => {
            latest_in_family(&target[LATEST_PREFIX.len()..], known)
        }
        _ => Some(target.to_string()),
    }
}

/// The default model; if its family has no model right now, the first available one.
pub fn resolve_default(default: &str, known: &[String]) -> String {
    resolve_target(default, known).unwrap_or_else(|| {
        known.first().cloned().unwrap_or_else(|| FALLBACK_CHAT_MODELS[0].to_string())
    })
}

/// Returns (Tachyon model id, how it was resolved).
///
/// Aliases win over pass-through so "claude-opus-5" maps by family even though
/// CLAUDE_OPUS_5 exists; Tachyon-style ids (GEMINI_4_ARGON, gemini-4-argon) pass through.
/// An alias whose "latest:" family has no model right now is skipped.
pub fn resolve_model(
    requested: &str,
    known: &[String],
    aliases: &[ModelAlias],
    default: &str,
) -> (String, String) {
    let lowered = requested.trim().to_lowercase();
    for alias in aliases {
        if fnmatch(&lowered, &alias.pattern.to_lowercase())
            && let Some(target) = resolve_target(&alias.target, known)
        {
            return (target, format!("alias {} -> {}", alias.pattern, alias.target));
        }
    }
    let norm = normalize_model_id(requested);
    if known.contains(&norm) {
        return (norm, "pass-through".into());
    }
    // A Claude row of Claude Code's /model list that keeps the family's name out of its id
    // ("tachyon/opus-5-5", see routing/claude.rs picker_key).
    let claude = format!("CLAUDE_{norm}");
    if known.contains(&claude) {
        return (claude, "pass-through".into());
    }
    (resolve_default(default, known), format!("default {default}"))
}

pub fn effort_from_budget(budget: i64, thresholds: &[(i64, String)]) -> String {
    thresholds
        .iter()
        .find(|(below, _)| budget < *below)
        .map(|(_, effort)| effort.clone())
        .unwrap_or_else(|| "MAX".into())
}

/// Pick the requested Tachyon effort (before snapping) and say where it came from.
pub fn resolve_effort(
    body: &Value,
    suffix_effort: Option<&str>,
    default: &str,
    thresholds: &[(i64, String)],
) -> (String, String) {
    if let Some(effort) = suffix_effort {
        return (effort.into(), "model suffix".into());
    }
    let sources = [
        ("tachyon_effort", &body["tachyon_effort"]), // set by OpenCode variants
        ("output_config.effort", &body["output_config"]["effort"]),
        ("effort", &body["effort"]),
        ("reasoning_effort", &body["reasoning_effort"]),
    ];
    for (source, word) in sources {
        if let Some(effort) = word.as_str().and_then(effort_word) {
            return (effort.into(), source.into());
        }
    }
    let thinking = &body["thinking"];
    if thinking["type"] == "enabled" && let Some(budget) = thinking["budget_tokens"].as_i64() {
        return (effort_from_budget(budget, thresholds), format!("thinking.budget_tokens={budget}"));
    }
    (default.into(), "default".into())
}

/// Shell-style wildcard match like Python's fnmatch.fnmatchcase: `*`, `?`, `[seq]`, `[!seq]`.
pub fn fnmatch(name: &str, pattern: &str) -> bool {
    let name: Vec<char> = name.chars().collect();
    let pattern: Vec<char> = pattern.chars().collect();
    fnmatch_at(&name, &pattern)
}

fn fnmatch_at(name: &[char], pattern: &[char]) -> bool {
    let Some((&p, rest)) = pattern.split_first() else {
        return name.is_empty();
    };
    match p {
        '*' => (0..=name.len()).any(|skip| fnmatch_at(&name[skip..], rest)),
        '?' => !name.is_empty() && fnmatch_at(&name[1..], rest),
        '[' => match (name.first(), class_end(rest)) {
            (Some(&c), Some(end)) => {
                let (negate, class) = match rest[..end].split_first() {
                    Some(('!', class)) => (true, class),
                    _ => (false, &rest[..end]),
                };
                class_contains(class, c) != negate && fnmatch_at(&name[1..], &rest[end + 1..])
            }
            // No closing bracket: "[" is a literal character.
            (Some(&c), None) => c == '[' && fnmatch_at(&name[1..], rest),
            (None, _) => false,
        },
        _ => name.first() == Some(&p) && fnmatch_at(&name[1..], rest),
    }
}

/// Index of the "]" closing a class that starts right after "[" (a leading "]" or "!]" is literal).
fn class_end(rest: &[char]) -> Option<usize> {
    let mut start = usize::from(rest.first() == Some(&'!'));
    if rest.get(start) == Some(&']') {
        start += 1;
    }
    rest[start.min(rest.len())..].iter().position(|&c| c == ']').map(|i| i + start)
}

fn class_contains(class: &[char], c: char) -> bool {
    let mut i = 0;
    while i < class.len() {
        if i + 2 < class.len() && class[i + 1] == '-' {
            if class[i] <= c && c <= class[i + 2] {
                return true;
            }
            i += 3;
        } else {
            if class[i] == c {
                return true;
            }
            i += 1;
        }
    }
    false
}

#[cfg(test)]
mod tests;
