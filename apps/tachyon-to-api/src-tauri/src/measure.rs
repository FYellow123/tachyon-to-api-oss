//! Measuring a model's message capacity from the app is not part of the public edition: this
//! file keeps the interface the rest of the app uses, and every measurement fails with
//! "measure.unavailable". The capacities come from catalog/models.json's default and from the
//! values entered in Settings → Advanced → Context capacity.

use std::future::Future;

use serde::Serialize;
use serde_json::Value;

use crate::problem::Problem;
use crate::tachyon::{TachyonClient, TachyonError};

#[allow(dead_code)] // only the window's "measure" events name them
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Kept,
    Cut,
    Unclear,
}

/// Tokens a measurement usually takes, and at most: none, since it never runs.
pub fn estimate_tokens(_model: &str, _start: usize) -> (f64, f64) {
    (0.0, 0.0)
}

pub struct Probe {
    pub text: String,
    pub codes: Vec<String>,
}

pub fn build_probe(_model: &str, _size: usize) -> Probe {
    Probe { text: String::new(), codes: Vec::new() }
}

pub fn judge(_reply: &str, _codes: &[String]) -> Verdict {
    Verdict::Unclear
}

/// What a measurement found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Found {
    pub capacity: usize,
    pub cut: Option<usize>,
    pub probes: usize,
}

pub async fn search<F, Fut>(_start: usize, _probe: F) -> Result<Found, Problem>
where
    F: FnMut(usize) -> Fut,
    Fut: Future<Output = Result<Verdict, Problem>>,
{
    Err(Problem::new("measure.unavailable"))
}

pub async fn ask(_tachyon: &TachyonClient, _payload: &Value) -> Result<String, TachyonError> {
    Err(TachyonError::of(501, Problem::new("measure.unavailable")))
}
