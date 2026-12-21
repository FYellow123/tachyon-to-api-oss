//! Errors from Tachyon (or from reaching it), and their messages.

use serde_json::Value;

use crate::json::truthy;
use crate::problem::Problem;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Auth,
    /// The user logged out in the app or closed its login window: no automatic login until
    /// they log in there.
    SignedOut,
    ProxyKey,
    Unreachable,
    /// The prompt is past what Tachyon keeps for the model; the message is Anthropic's own
    /// wording, which clients match to compact, so it is never localized.
    TooLong,
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct TachyonError {
    pub status: u16,
    pub message: String,
    /// Why, when the status alone does not tell (picks the localized hint for clients).
    pub kind: Option<ErrorKind>,
    /// What went wrong for a person (the window), when the app words it itself; else
    /// `problem()` words it from the kind, with `message` as the details.
    pub problem: Option<Problem>,
}

impl TachyonError {
    pub fn new(status: u16, message: impl Into<String>) -> Self {
        Self { status, message: message.into(), kind: None, problem: None }
    }

    /// One the app words itself; `message` is its English, for the client and the log.
    pub fn of(status: u16, problem: Problem) -> Self {
        Self { status, message: problem.to_string(), kind: None, problem: Some(problem) }
    }

    /// What went wrong, for the window.
    pub fn problem(&self) -> Problem {
        if let Some(problem) = &self.problem {
            return problem.clone();
        }
        let problem = Problem::new(&format!("tachyon.{}", crate::i18n::error_kind(self)));
        match self.kind {
            Some(ErrorKind::SignedOut | ErrorKind::ProxyKey) => problem, // the message says no more
            _ => problem.because(&self.message),
        }
    }

    /// An "error" event among a reply's events (the agent failed), as an error.
    pub fn agent(event: &Value) -> Self {
        let code = match &event["error_code"] {
            Value::String(code) if !code.is_empty() => code.clone(),
            Value::String(_) | Value::Null => "unknown".to_string(),
            other => other.to_string(),
        };
        Self::of(502, Problem::new("tachyon.agent").arg("code", code))
    }

    pub fn auth_expired(reason: Problem) -> Self {
        Self {
            status: 401,
            message: format!("Not logged in to Tachyon ({reason}). Log in again from the Tachyon to API window."),
            kind: Some(ErrorKind::Auth),
            problem: Some(Problem::new("tachyon.auth").within(reason)),
        }
    }

    pub fn signed_out() -> Self {
        Self {
            status: 401,
            message: "Tachyon to API is not logged in to Tachyon. Log in from its window (Status page) and try again.".into(),
            kind: Some(ErrorKind::SignedOut),
            problem: None,
        }
    }

    /// Anthropic's 400 for an over-long prompt: Claude Code and OpenCode compact on it.
    pub fn too_long(tokens: usize, maximum: usize) -> Self {
        Self {
            status: 400,
            message: format!("prompt is too long: {tokens} tokens > {maximum} maximum"),
            kind: Some(ErrorKind::TooLong),
            problem: Some(Problem::new("tachyon.too_long").arg("tokens", tokens).arg("maximum", maximum)),
        }
    }
}

/// An error and its causes, e.g. "error sending request: client error (Connect): ...".
pub fn error_chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// Turn Tachyon's error body into a message; errorCode says why, e.g. CREDIT_EXHAUSTED or
/// USER_USAGE_LIMIT_EXCEEDED on a 403.
pub fn error_text(body: &str) -> String {
    let short = || if body.is_empty() { "empty response".to_string() } else { body.chars().take(500).collect() };
    let Ok(data) = serde_json::from_str::<Value>(body) else { return short() };
    let Some(object) = data.as_object() else { return body.chars().take(500).collect() };
    let code = object.get("errorCode").filter(|c| truthy(c)).map(|c| format!("errorCode={}", plain(c)));
    for key in ["error", "message", "detail"] {
        if let Some(value) = object.get(key).filter(|v| truthy(v)) {
            return match &code {
                Some(code) => format!("{} ({code})", plain(value)),
                None => plain(value),
            };
        }
    }
    code.unwrap_or_else(|| body.chars().take(500).collect())
}

fn plain(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_text_keeps_the_error_code() {
        assert_eq!(
            error_text(r#"{"message": "Forbidden", "errorCode": "CREDIT_EXHAUSTED"}"#),
            "Forbidden (errorCode=CREDIT_EXHAUSTED)"
        );
        assert_eq!(error_text(r#"{"errorCode": "SUBSCRIPTION_NOT_FOUND"}"#), "errorCode=SUBSCRIPTION_NOT_FOUND");
        assert_eq!(error_text(r#"{"error": "bad"}"#), "bad");
        assert_eq!(error_text(""), "empty response");
        assert_eq!(error_text("<html>oops"), "<html>oops");
    }
}
