//! Model facts Tachyon does not tell: each model's message capacity, effort tiers and whether
//! it works at all. They live in catalog/models.json at the repository root, which is built
//! into the app and also fetched from the repository (app/model_data.rs), so a measured value
//! reaches every user without a release. The user's own values ([models] capacity in
//! config.toml, typed in or measured in the app) win over both.
//!
//! The current catalog is process-wide (like the UI language). Tests read it but never change
//! it; they build their own `Catalog` instead.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock, RwLock};

use serde::{Deserialize, Serialize};

use super::EFFORTS;

/// The file built into the app (repository root: catalog/models.json).
const BUILTIN: &str = include_str!("../../../../../catalog/models.json");
/// The file format this version reads; a copy in another format is ignored.
const FORMAT: u32 = 1;
/// Sane capacities, in bytes.
pub const MIN_CAPACITY: usize = 10_000;
pub const MAX_CAPACITY: usize = 100_000_000;
/// A model left out of the clients' model lists.
const UNUSABLE: &str = "unusable";

/// catalog/models.json.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelData {
    pub format: u32,
    /// Higher wins: a fetched copy is used only when it is newer than what the app has.
    pub revision: u64,
    #[serde(default)]
    pub updated: String,
    /// For models without a measured capacity.
    pub default_capacity: usize,
    #[serde(default)]
    pub models: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// UTF-8 bytes of one message Tachyon passes on intact (see catalog::capacity_bytes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capacity: Option<usize>,
    /// Tiers the web UI offers; None = all of them, empty = none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<String>>,
    /// "unusable": left out of the clients' model lists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// For the maintainers (not shown in the window).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// When the capacity was measured ("YYYY-MM-DD").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured: Option<String>,
}

impl ModelData {
    /// Parse and check a copy of catalog/models.json.
    pub fn parse(text: &str) -> Result<ModelData, String> {
        let data: ModelData = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
        if data.format != FORMAT {
            return Err(format!("format {} (this version reads format {FORMAT})", data.format));
        }
        let sane = |bytes: usize| (MIN_CAPACITY..=MAX_CAPACITY).contains(&bytes);
        if !sane(data.default_capacity) {
            return Err(format!("default_capacity {} is out of range", data.default_capacity));
        }
        if let Some((model, _)) = data.models.iter().find(|(_, e)| e.capacity.is_some_and(|c| !sane(c))) {
            return Err(format!("the capacity of {model} is out of range"));
        }
        Ok(data)
    }
}

/// The built-in file (tested to parse).
pub fn builtin() -> ModelData {
    ModelData::parse(BUILTIN).expect("the built-in catalog/models.json is valid")
}

/// Where a capacity comes from (CapacitySource in src/api.ts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The user's own value ([models] capacity).
    Override,
    /// catalog/models.json fetched from the repository.
    Remote,
    /// catalog/models.json built into the app.
    Builtin,
    /// Not measured: the file's default_capacity.
    Default,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Capacity {
    pub bytes: usize,
    pub source: Source,
}

/// The model facts in effect: the newer of the built-in and the fetched file, and the user's
/// capacities on top.
#[derive(Debug, Clone)]
pub struct Catalog {
    data: ModelData,
    /// `data` was fetched (or read from the cache of a fetched copy).
    remote: bool,
    overrides: BTreeMap<String, usize>,
}

impl Catalog {
    pub fn new(data: ModelData, remote: bool, overrides: BTreeMap<String, usize>) -> Self {
        Self { data, remote, overrides }
    }

    pub fn revision(&self) -> u64 {
        self.data.revision
    }

    pub fn data(&self) -> &ModelData {
        &self.data
    }

    /// The file in effect was fetched from the repository (else it is the built-in one).
    pub fn remote(&self) -> bool {
        self.remote
    }

    fn entry(&self, model: &str) -> Option<&Entry> {
        self.data.models.get(model)
    }

    /// The capacity in effect.
    pub fn capacity(&self, model: &str) -> Capacity {
        match self.overrides.get(model) {
            Some(&bytes) => Capacity { bytes, source: Source::Override },
            None => self.file_capacity(model),
        }
    }

    /// The capacity without the user's value: what the file says.
    pub fn file_capacity(&self, model: &str) -> Capacity {
        match self.entry(model).and_then(|e| e.capacity) {
            Some(bytes) => Capacity { bytes, source: if self.remote { Source::Remote } else { Source::Builtin } },
            None => Capacity { bytes: self.data.default_capacity, source: Source::Default },
        }
    }

    /// Effort tiers the model offers, in EFFORTS order (unknown models: all of them).
    pub fn efforts(&self, model: &str) -> Vec<&'static str> {
        match self.entry(model).and_then(|e| e.efforts.as_ref()) {
            Some(listed) => EFFORTS.iter().copied().filter(|e| listed.iter().any(|l| l.eq_ignore_ascii_case(e))).collect(),
            None => EFFORTS.to_vec(),
        }
    }

    /// False for a model the file marks "unusable".
    pub fn usable(&self, model: &str) -> bool {
        self.entry(model).and_then(|e| e.status.as_deref()) != Some(UNUSABLE)
    }

    /// Use `data` if it is newer than the file in effect.
    fn adopt(&mut self, data: ModelData) -> bool {
        if data.revision <= self.data.revision {
            return false;
        }
        self.data = data;
        self.remote = true;
        true
    }
}

static CURRENT: LazyLock<RwLock<Arc<Catalog>>> =
    LazyLock::new(|| RwLock::new(Arc::new(Catalog::new(builtin(), false, BTreeMap::new()))));

/// The catalog in effect.
pub fn current() -> Arc<Catalog> {
    CURRENT.read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn change(update: impl FnOnce(&mut Catalog) -> bool) -> bool {
    let mut current = CURRENT.write().unwrap_or_else(|e| e.into_inner());
    let mut next = (**current).clone();
    let changed = update(&mut next);
    if changed {
        *current = Arc::new(next);
    }
    changed
}

/// A fetched copy of catalog/models.json: used if it is newer than the one in effect.
pub fn adopt(data: ModelData) -> bool {
    change(|catalog| catalog.adopt(data))
}

/// The user's capacities ([models] capacity).
pub fn set_overrides(overrides: BTreeMap<String, usize>) -> bool {
    change(|catalog| {
        let changed = catalog.overrides != overrides;
        catalog.overrides = overrides;
        changed
    })
}

#[cfg(test)]
mod tests;
