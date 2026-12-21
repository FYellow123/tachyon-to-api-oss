//! Updates (decisions.md "重构：自动更新", "更新来源的顺序"): Bitbucket and GitHub each serve a
//! manifest from the repository's releases/ folder (written by the release workflow). At startup
//! and every 24 hours Bitbucket is asked first; GitHub is asked when Bitbucket fails or has nothing
//! newer. The first newer version whose download and signature check out is kept. It is installed
//! when the app quits, without any window, and the app is not started again; or when the user
//! chooses "restart to install", behind the app's own progress window, and the app is started
//! again (install.rs). An update that was not installed (the computer shut down, say) is
//! downloaded again by the next run.

pub mod install;

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde::Serialize;
use tauri::AppHandle;
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::problem::Problem;

pub const CHECK_EVERY: Duration = Duration::from_secs(24 * 3600);
/// For a whole request, the download included.
const TIMEOUT: Duration = Duration::from_secs(600);
/// For reading a manifest: a source that does not answer must not hold up the next one.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);

/// A read-only HTTP access token of the Bitbucket repository (it reads that repository and
/// nothing else). In the source by the maintainer's choice, so that every release build updates
/// itself without anyone entering a token.
const BITBUCKET_TOKEN: &str = "";
/// A read-only token for the GitHub repository, built in by the release workflow.
const GITHUB_TOKEN: Option<&str> = option_env!("TACHYON_GITHUB_TOKEN");
const GITHUB_MANIFEST: &str =
    "https://api.github.com/repos/FYellow123/tachyon-to-api-oss/contents/releases/latest-github.json?ref=main";
const BITBUCKET_MANIFEST: &str = "https://atlassian.example.com/bitbucket/rest/api/latest/projects/\
    ~USER/repos/tachyon-to-api/raw/releases/latest-bitbucket.json?at=refs%2Fheads%2Fmain";
/// Testing: a manifest URL used instead of the repositories, without credentials (the signature
/// still has to match the built-in public key).
const MANIFEST_ENV: &str = "TACHYON_UPDATE_MANIFEST";
/// catalog/models.json on main (see catalog/data.rs), from the same repositories.
const GITHUB_CATALOG: &str = "https://api.github.com/repos/FYellow123/tachyon-to-api-oss/contents/catalog/models.json?ref=main";
const BITBUCKET_CATALOG: &str = "https://atlassian.example.com/bitbucket/rest/api/latest/projects/\
    ~USER/repos/tachyon-to-api/raw/catalog/models.json?at=refs%2Fheads%2Fmain";
/// Testing: a catalog URL used instead of the repositories, without credentials.
const CATALOG_ENV: &str = "TACHYON_MODEL_CATALOG";

/// What the window shows (UpdateState in src/api.ts).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum UpdateState {
    /// A development build: it has no source.
    Off,
    Checking,
    /// `checked`: local time of the check.
    Latest { checked: String },
    Downloading { version: String },
    /// Downloaded and verified: installed when the app quits.
    Ready { version: String },
    Failed { error: Problem },
}

/// A file in the repositories: the update manifest, or catalog/models.json.
pub struct Source {
    pub name: &'static str,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
}

/// The update sources in the order they are asked: Bitbucket, then GitHub when the build has its token.
pub fn sources() -> Vec<Source> {
    if let Ok(manifest) = std::env::var(MANIFEST_ENV) {
        return vec![Source { name: "test", url: manifest, headers: Vec::new() }];
    }
    if cfg!(debug_assertions) {
        return Vec::new(); // a development build is never replaced by a release
    }
    repository_files(GITHUB_MANIFEST, BITBUCKET_MANIFEST)
}

/// Where catalog/models.json is fetched from: the same repositories as updates, in the same
/// order. A development build uses the file it was built with (fetching only with the test override).
pub fn catalog_sources() -> Vec<Source> {
    if let Ok(url) = std::env::var(CATALOG_ENV) {
        return vec![Source { name: "test", url, headers: Vec::new() }];
    }
    if cfg!(debug_assertions) {
        return Vec::new();
    }
    repository_files(GITHUB_CATALOG, BITBUCKET_CATALOG)
}

#[allow(clippy::const_is_empty)] // empty in the open-source edition
fn repository_files(github: &str, bitbucket: &str) -> Vec<Source> {
    if BITBUCKET_TOKEN.is_empty() {
        return Vec::new(); // the open-source edition has no update source
    }
    let mut sources = vec![Source {
        name: "Bitbucket",
        url: bitbucket.into(),
        headers: vec![("Authorization", format!("Bearer {BITBUCKET_TOKEN}"))],
    }];
    if let Some(token) = GITHUB_TOKEN.filter(|t| !t.is_empty()) {
        sources.push(Source {
            name: "GitHub",
            url: github.into(),
            headers: vec![
                ("Authorization", format!("Bearer {token}")),
                // The file itself, not its metadata (also for the download).
                ("Accept", "application/vnd.github.raw".into()),
                ("X-GitHub-Api-Version", "2022-11-28".into()),
            ],
        });
    }
    sources
}

/// A downloaded, verified update waiting for the app to quit.
pub struct Pending {
    update: Update,
    bytes: Vec<u8>,
    source: &'static str,
}

impl Pending {
    pub fn version(&self) -> &str {
        &self.update.version
    }
}

pub enum Outcome {
    /// Nothing newer than the running version.
    Latest,
    /// The newest version is the one already downloaded.
    Unchanged,
    Downloaded(Box<Pending>),
}

async fn check(app: &AppHandle, source: &Source) -> Result<Option<Update>, Problem> {
    let url: tauri::Url = source.url.parse().map_err(|e| Problem::new("update.bad_url").because(e))?;
    let proxy = crate::net::proxy(&url);
    let mut builder = app
        .updater_builder()
        .endpoints(vec![url])
        .map_err(Problem::error)?
        .timeout(TIMEOUT)
        .restart_after_install(false);
    // The updater's own HTTP client does not find the proxy the system detects by itself (net.rs).
    if let Some(proxy) = proxy {
        builder = builder.proxy(proxy);
    }
    for (name, value) in &source.headers {
        builder = builder.header(*name, value.as_str()).map_err(Problem::error)?;
    }
    let updater = builder.build().map_err(Problem::error)?;
    match tokio::time::timeout(CHECK_TIMEOUT, updater.check()).await {
        Ok(result) => result.map_err(Problem::error),
        Err(_) => Err(Problem::new("update.no_answer").arg("seconds", CHECK_TIMEOUT.as_secs())),
    }
}

/// Whether the version a source offers is worth downloading when `have` is downloaded already
/// (a source that lags behind must not replace it with an older one).
fn newer(offered: &str, have: Option<&str>) -> bool {
    let Some(have) = have else { return true };
    match (semver::Version::parse(offered), semver::Version::parse(have)) {
        (Ok(offered), Ok(have)) => offered > have,
        _ => offered != have,
    }
}

/// Ask the sources in turn and keep the first newer version that downloads and verifies; the
/// next source is asked when one fails, has nothing newer, or its download fails. `have`: the
/// version already downloaded; `downloading` is told which version is being fetched.
pub async fn check_and_download(
    app: &AppHandle,
    sources: &[Source],
    have: Option<&str>,
    downloading: impl Fn(&str),
) -> Result<Outcome, Problem> {
    let mut errors = Vec::new();
    // A source answered, and had nothing newer than the running and the downloaded version.
    let mut answered = false;
    let mut download_failed = false;
    for source in sources {
        let name = source.name;
        let update = match check(app, source).await {
            Ok(Some(update)) if newer(&update.version, have) => update,
            Ok(_) => {
                answered = true;
                continue;
            }
            Err(e) => {
                log::warn!("update check on {name} failed: {e}");
                errors.push(Problem::new("update.source").arg("source", name).within(e));
                continue;
            }
        };
        let version = update.version.clone();
        log::info!("update {version} found on {name}; downloading");
        downloading(&version);
        match update.download(|_, _| {}, || {}).await {
            Ok(bytes) => {
                log::info!("update {version} downloaded from {name} ({} bytes); installed when the app quits", bytes.len());
                return Ok(Outcome::Downloaded(Box::new(Pending { update, bytes, source: name })));
            }
            Err(e) => {
                log::warn!("downloading the update from {name} failed: {e}");
                errors.push(Problem::new("update.source").arg("source", name).within(Problem::error(e)));
                download_failed = true;
            }
        }
    }
    // One source answering "nothing newer" is enough, unless a newer version could not be downloaded.
    if download_failed || !answered {
        return Err(Problem::all(errors).unwrap_or_else(|| Problem::new("update.no_source")));
    }
    Ok(if have.is_some() { Outcome::Unchanged } else { Outcome::Latest })
}

/// Install a downloaded update at the end of quitting (install.rs). `restart`: the user chose
/// "restart to install", so the progress is shown and the app is started again. On Windows the
/// update process takes over, and this returns for the app to exit; when that cannot be (or did
/// not work last time), the updater plugin starts the installer, with the installer's own
/// progress bar and without starting the app again, and ends the process. On macOS the app is
/// replaced from here, and restarts itself when `restart` is set by then.
pub async fn install(app: &AppHandle, pending: Pending, restart: &AtomicBool, log_file: &Path) {
    let Pending { update, bytes, source } = pending;
    log::info!("installing update {} (from {source})", update.version);
    #[cfg(windows)]
    {
        let _ = app;
        if install::plain() {
            log::info!("the plain way: the installer shows its own progress");
        } else {
            let show = restart.load(std::sync::atomic::Ordering::SeqCst);
            match install::hand_over(&bytes, &update.version, show, crate::i18n::ui_language(), log_file) {
                Ok(()) => return,
                Err(e) => log::warn!("{e}; installing the plain way"),
            }
        }
        if let Err(e) = update.install(&bytes) {
            log::error!("cannot install update {}: {e}", update.version);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = log_file;
        install::in_place(app, update, bytes, restart).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_downloaded_version_is_only_replaced_by_a_newer_one() {
        assert!(newer("1.0.1", None));
        assert!(newer("0.10.0", Some("0.2.0")));
        assert!(newer("1.0.0", Some("1.0.0-beta.1")));
        assert!(!newer("1.0.1", Some("1.0.1")));
        assert!(!newer("1.0.1", Some("1.0.2")));
        assert!(newer("junk", Some("1.0.2")));
        assert!(!newer("junk", Some("junk")));
    }

    #[ignore = "needs the update sources the open-source edition leaves out"]
    #[test]
    fn bitbucket_is_asked_before_github() {
        let sources = repository_files(GITHUB_MANIFEST, BITBUCKET_MANIFEST);
        assert_eq!((sources[0].name, sources[0].url.as_str()), ("Bitbucket", BITBUCKET_MANIFEST));
        assert!(sources[0].headers.iter().any(|(name, value)| *name == "Authorization" && value.starts_with("Bearer BBDC-")));
        // GitHub only when the build has its token (the release workflow's).
        assert_eq!(sources.len(), 1 + usize::from(GITHUB_TOKEN.is_some_and(|t| !t.is_empty())));
        assert!(sources[1..].iter().all(|s| s.name == "GitHub" && s.url == GITHUB_MANIFEST));
    }

    #[test]
    fn development_builds_have_no_source() {
        // Tests run as debug builds; the test override is not set here.
        if std::env::var(MANIFEST_ENV).is_err() {
            assert!(sources().is_empty());
        }
        if std::env::var(CATALOG_ENV).is_err() {
            assert!(catalog_sources().is_empty());
        }
    }

    #[test]
    fn manifest_urls_parse() {
        for url in [GITHUB_MANIFEST, BITBUCKET_MANIFEST, GITHUB_CATALOG, BITBUCKET_CATALOG] {
            let parsed: url::Url = url.parse().unwrap();
            assert_eq!(parsed.scheme(), "https");
            assert!(parsed.path().ends_with(".json"), "{url}");
            assert!(!url.contains(' '), "{url}");
        }
    }
}
