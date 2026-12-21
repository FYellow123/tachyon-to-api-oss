//! What went wrong, for a person to read: a sentence (`key` + `args`) and why (`cause`), worded
//! by whoever shows it in the language of the moment. The window words it itself, so its text
//! follows a change of language; the Rust side words it for the tray's notifications; the log
//! gets English with the system's own text of every cause (`Display`).
//!
//! The sentences are in src/i18n/problems.json, shared with the window. A cause is an error of
//! the system or a library in its own words; the common ones (access denied, timed out, host
//! not found…) are recognized and worded by the app (`classify`), the others are shown as they
//! are, after "details:". Text for a client or for the model stays English and does not come
//! through here.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::tachyon::error_chain;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub key: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub args: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<Box<Cause>>,
    /// Other problems of the same thing, after this one ("Bitbucket: …; GitHub: …").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<Problem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Cause {
    /// An error of the system or a library in its own words; `kind` when it is a common one
    /// that the app words itself (a key of `causes` in problems.json).
    Error {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        text: String,
    },
    /// Another problem under this one: "cannot route Claude Code: cannot write …".
    Problem { problem: Problem },
}

impl Problem {
    pub fn new(key: &str) -> Self {
        debug_assert!(TABLE.problems.contains_key(key), "{key} is not in problems.json");
        Self { key: key.to_string(), args: BTreeMap::new(), cause: None, also: Vec::new() }
    }

    pub fn arg(mut self, name: &str, value: impl fmt::Display) -> Self {
        self.args.insert(name.to_string(), value.to_string());
        self
    }

    /// Only an error in its own words, where the sentence around it is the window's.
    pub fn error(error: impl fmt::Display) -> Self {
        Self::new("error").because(error)
    }

    /// Why: an error in its own words (an io::Error, a library's error, a process's output).
    pub fn because(mut self, error: impl fmt::Display) -> Self {
        let text = error.to_string();
        self.cause = Some(Box::new(Cause::Error { kind: classify(&text).map(str::to_string), text }));
        self
    }

    /// Why: an error and its sources ("error sending request: … : dns error: …").
    pub fn because_chain(self, error: &dyn std::error::Error) -> Self {
        self.because(error_chain(error))
    }

    /// Why: another problem.
    pub fn within(mut self, inner: Problem) -> Self {
        self.cause = Some(Box::new(Cause::Problem { problem: inner }));
        self
    }

    /// Only why, when this is the problem `key`: where the text around it says that much already
    /// ("Confluence cannot be reached: <why>").
    pub fn beyond(self, key: &str) -> Problem {
        if self.key != key || self.cause.is_none() || !self.also.is_empty() {
            return self;
        }
        match *self.cause.expect("checked above") {
            Cause::Problem { problem } => problem,
            cause @ Cause::Error { .. } => Problem { key: "error".into(), args: BTreeMap::new(), cause: Some(Box::new(cause)), also: Vec::new() },
        }
    }

    /// Several problems as one: the first, then the others.
    pub fn all(mut problems: Vec<Problem>) -> Option<Problem> {
        if problems.is_empty() {
            return None;
        }
        let mut first = problems.remove(0);
        first.also.extend(problems);
        Some(first)
    }

    /// In "ja", "zh" or "en" (anything else: English), as the window words it.
    pub fn text(&self, lang: &str) -> String {
        self.words(lang, false)
    }

    fn words(&self, lang: &str, log: bool) -> String {
        let mut text = self.one(lang, log);
        for other in &self.also {
            text.push_str(if matches!(lang, "ja" | "zh") { "；" } else { "; " });
            text.push_str(&other.words(lang, log));
        }
        text
    }

    fn one(&self, lang: &str, log: bool) -> String {
        let args: Vec<(&str, &str)> = self.args.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let sentence = match TABLE.problems.get(&self.key) {
            Some(texts) => crate::i18n::fill(texts.get(lang), &args),
            None => self.key.clone(),
        };
        let Some(cause) = &self.cause else { return sentence };
        let (why, raw) = match &**cause {
            Cause::Problem { problem } => {
                let inner = problem.words(lang, log);
                return match lang {
                    "ja" | "zh" => format!("{sentence}：{inner}"),
                    _ => format!("{sentence}: {inner}"),
                };
            }
            Cause::Error { kind, text } => match kind.as_ref().and_then(|k| TABLE.causes.get(k)) {
                Some(texts) if !log => (texts.get(lang).to_string(), false),
                _ => (text.clone(), true),
            },
        };
        if sentence.is_empty() {
            return why; // Problem::error
        }
        match (lang, raw) {
            ("ja", true) => format!("{sentence}（詳細：{why}）"),
            ("zh", true) => format!("{sentence}（详情：{why}）"),
            ("ja" | "zh", false) => format!("{sentence}（{why}）"),
            _ => format!("{sentence} ({why})"),
        }
    }
}

/// English, with the system's own text of each cause: for the log.
impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.words("en", true))
    }
}

impl std::error::Error for Problem {}

#[derive(Deserialize)]
struct Table {
    problems: HashMap<String, Texts>,
    causes: HashMap<String, Texts>,
}

#[derive(Deserialize)]
struct Texts {
    en: String,
    ja: String,
    zh: String,
}

impl Texts {
    fn get(&self, lang: &str) -> &str {
        match lang {
            "ja" => &self.ja,
            "zh" => &self.zh,
            _ => &self.en,
        }
    }
}

static TABLE: LazyLock<Table> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../src/i18n/problems.json")).expect("src/i18n/problems.json"));

/// The common kind of an error's text, if it is one: by the OS error code where there is one
/// (Windows words its messages in its own display language, the code is the same), else by the
/// English words of the libraries (reqwest, hyper, rustls, std).
pub fn classify(text: &str) -> Option<&'static str> {
    static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"os error (\d+)").expect("regex"));
    if let Some(kind) = CODE.captures(text).and_then(|c| c[1].parse().ok()).and_then(by_code) {
        return Some(kind);
    }
    let lower = text.to_lowercase();
    // The first that matches wins: a proxy's refusal also says the connection broke off.
    const WORDS: &[(&str, &str)] = &[
        ("proxy authorization required", "proxy_auth"),
        ("proxy authentication required", "proxy_auth"),
        ("certificate", "certificate"),
        ("dns error", "dns"),
        ("failed to lookup address", "dns"),
        ("no such host", "dns"),
        ("connection refused", "refused"),
        ("timed out", "timeout"),
        ("deadline has elapsed", "timeout"),
        ("network is unreachable", "network_unreachable"),
        ("connection reset", "connection_lost"),
        ("connection closed before message completed", "connection_lost"),
        ("broken pipe", "connection_lost"),
        ("permission denied", "denied"),
        ("access is denied", "denied"),
        ("no such file or directory", "not_found"),
        ("address already in use", "addr_in_use"),
        ("assign requested address", "addr_unavailable"),
        ("no space left", "disk_full"),
    ];
    WORDS.iter().find(|(words, _)| lower.contains(words)).map(|(_, kind)| *kind)
}

#[cfg(windows)]
fn by_code(code: u32) -> Option<&'static str> {
    Some(match code {
        5 => "denied",
        2 | 3 => "not_found",
        32 | 33 => "in_use",
        112 => "disk_full",
        10048 => "addr_in_use",
        10049 => "addr_unavailable",
        10060 => "timeout",
        10061 => "refused",
        64 | 10053 | 10054 => "connection_lost",
        1231 | 10051 | 10065 => "network_unreachable",
        11001 | 11004 => "dns",
        53 => "network_path",
        67 => "share_not_found",
        1326 => "logon_failure",
        1219 => "multiple_connections",
        _ => return None,
    })
}

/// macOS (and the other Unixes, as far as these codes agree).
#[cfg(not(windows))]
fn by_code(code: u32) -> Option<&'static str> {
    Some(match code {
        1 | 13 => "denied",
        2 => "not_found",
        16 | 26 => "in_use",
        28 => "disk_full",
        48 => "addr_in_use",
        49 => "addr_unavailable",
        60 => "timeout",
        61 => "refused",
        32 | 54 | 57 => "connection_lost",
        51 | 65 => "network_unreachable",
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
