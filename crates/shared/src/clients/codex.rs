//! What tells an installed Codex apart.

use std::path::{Path, PathBuf};

/// Its package, and the app in it as Windows' shell names it.
pub const PACKAGE: &str = "OpenAI.Codex";

pub fn exe() -> String {
    format!("codex{}", std::env::consts::EXE_SUFFIX)
}

/// Codex in OpenAI's desktop app on a Mac: a package of its own in the bundle (26.1215), or the
/// program itself (older ones).
pub fn in_bundle(app: &Path) -> Option<PathBuf> {
    let resources = app.join("Contents").join("Resources");
    [resources.join("codex-cli").join("bin").join("codex"), resources.join("codex")].into_iter().find(|program| program.is_file())
}
