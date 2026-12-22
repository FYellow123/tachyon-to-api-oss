//! Codex, as its command line or as the desktop app (the user picks one).
//!
//! The command line is installed the way OpenAI's install.ps1 / install.sh do it: the latest
//! release's package, checked against the SHA-256 its release lists, unpacked into
//! `<Codex's folder>/packages/standalone/releases/<version>-<system>`, `current` pointing at it,
//! and the command folder pointing into that. Codex updates such an install by itself.
//!
//! The desktop app is OpenAI's ChatGPT app, which Codex is a part of. On Windows its package
//! brings a system service, which only an administrator may install, or the Microsoft Store for
//! any user: winget asks the Store for it (tried on 26.1215 without administrator rights). On
//! macOS it is a disk image.
//!
//! An installed Codex is also asked for what only it knows: whether it can read a model list,
//! the list it comes with, and a login it keeps in the system's keychain.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{detect, download, remove_all, run, Installation, Kind, Places, Report};
use crate::problem::Problem;
use crate::routing::{codex_login, Client, CodexLogin, CodexOwn};

const LATEST: &str = "https://releases.openai.com/codex/channels/latest";
const RELEASES: &str = "https://releases.openai.com/codex/releases";
const DESKTOP_DMG: &str = "https://persistent.oaistatic.com/codex-app-prod/ChatGPT.dmg";
/// OpenAI's team at Apple, which signs its apps (Codex's own `codex app` checks for it too).
const APPLE_TEAM: &str = "2DC432GLL2";
/// The desktop app in the Microsoft Store.
const STORE_ID: &str = "9PLM9XGG6VKS";
/// Its package, and the app in it as Windows' shell names it.
pub(super) const PACKAGE: &str = "OpenAI.Codex";
pub(super) const SHELL_APP: &str = r"shell:AppsFolder\OpenAI.Codex_2p2nqsd0c76g0!App";
/// About a gigabyte, downloaded by the Store.
const STORE_TIMEOUT: Duration = Duration::from_secs(3600);
const REMOVE_TIMEOUT: Duration = Duration::from_secs(600);
/// What an installed Codex may take to answer a question.
const ASK_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) fn exe() -> String {
    format!("codex{}", std::env::consts::EXE_SUFFIX)
}

/// OpenAI's name for this system.
fn target() -> Option<&'static str> {
    let arm = super::on_arm();
    match std::env::consts::OS {
        "windows" => Some(if arm { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }),
        "macos" => Some(if arm { "aarch64-apple-darwin" } else { "x86_64-apple-darwin" }),
        _ => None,
    }
}

/// What the app can install here, the command line first.
pub(super) fn installs() -> Vec<Kind> {
    let desktop = cfg!(target_os = "macos") || winget().is_some();
    let kinds = [(Kind::Native, target().is_some()), (Kind::Desktop, desktop)];
    kinds.into_iter().filter(|(_, can)| *can).map(|(kind, _)| kind).collect()
}

/// winget's command (an app execution alias: exists() cannot follow it).
fn winget() -> Option<PathBuf> {
    let alias = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?.join("Microsoft").join("WindowsApps").join("winget.exe");
    (cfg!(windows) && alias.symlink_metadata().is_ok()).then_some(alias)
}

pub(super) async fn install(kind: Kind, http: &reqwest::Client, work: &Path, report: &dyn Report) -> Result<String, Problem> {
    let places = Places::for_user().ok_or_else(|| Problem::new("clients.no_home"))?;
    match kind {
        Kind::Desktop if cfg!(windows) => install_from_store(&places, report).await,
        Kind::Desktop => {
            let response = download::get(http, DESKTOP_DMG).await?;
            let dmg = work.join("ChatGPT.dmg");
            log::info!("installing the ChatGPT desktop app, with Codex in it");
            download::save(response, &dmg, None, report).await?;
            report.installing();
            super::opencode::install_app(&dmg, work, Some(APPLE_TEAM)).await?;
            installed_version(&places, Kind::Desktop)
        }
        _ => install_command_line(&places, http, work, report).await,
    }
}

fn installed_version(places: &Places, kind: Kind) -> Result<String, Problem> {
    let found = detect(Client::Codex, places).into_iter().find(|i| i.kind == kind);
    let found = found.ok_or_else(|| Problem::new("codex.not_found"))?;
    Ok(found.version.unwrap_or_default())
}

/// The Store reports no progress through winget: the window shows that it is being installed.
async fn install_from_store(places: &Places, report: &dyn Report) -> Result<String, Problem> {
    let winget = winget().ok_or_else(|| Problem::new("codex.no_winget"))?;
    report.installing();
    log::info!("installing the ChatGPT desktop app, with Codex in it, from the Microsoft Store");
    let mut command = Command::new(winget);
    command.args(["install", "--id", STORE_ID, "--source", "msstore", "--silent", "--accept-package-agreements", "--accept-source-agreements", "--disable-interactivity"]);
    run(command, STORE_TIMEOUT).await?;
    installed_version(places, Kind::Desktop)
}

/// The version and the package's SHA-256 in a release as OpenAI lists it.
fn release(text: &str, package: &str) -> Result<(String, String), Problem> {
    let release: Value = serde_json::from_str(text).map_err(|e| Problem::new("file.parse").arg("path", LATEST).because(e))?;
    let version = release["tag_name"].as_str().and_then(|tag| tag.strip_prefix("rust-v")).filter(|v| semver::Version::parse(v).is_ok());
    let version = version.ok_or_else(|| Problem::new("codex.no_version"))?;
    let asset = release["assets"].as_array().into_iter().flatten().find(|asset| asset["name"] == package);
    let digest = asset.and_then(|asset| asset["digest"].as_str()?.strip_prefix("sha256:")).filter(|d| download::is_sha256(d));
    let digest = digest.ok_or_else(|| Problem::new("codex.no_package").arg("file", package))?;
    Ok((version.to_string(), digest.to_lowercase()))
}

async fn install_command_line(places: &Places, http: &reqwest::Client, work: &Path, report: &dyn Report) -> Result<String, Problem> {
    let target = target().ok_or_else(|| Problem::new("codex.no_build"))?;
    let package = format!("codex-package-{target}.tar.gz");
    let (version, digest) = release(&download::text(http, LATEST).await?, &package)?;
    log::info!("installing Codex {version} ({target})");
    let archive = work.join(&package);
    let response = download::get(http, &format!("{RELEASES}/{version}/{package}")).await?;
    let saved = download::save(response, &archive, None, report).await?;
    if saved.sha256 != digest {
        return Err(Problem::new("codex.checksum").arg("file", &package).because(format!("SHA-256 {}, {digest} expected", saved.sha256)));
    }
    report.installing();
    let places = places.clone();
    let name = format!("{version}-{target}");
    let placed = tokio::task::spawn_blocking(move || put_in_place(&archive, &name, &places));
    placed.await.map_err(Problem::error)??;
    Ok(version)
}

/// Unpack the package, and point `current` and the command folder at it.
fn put_in_place(archive: &Path, name: &str, places: &Places) -> Result<(), Problem> {
    let failed = |path: &Path| {
        let problem = Problem::new("file.create").arg("path", path.display());
        move |e: std::io::Error| problem.because(e)
    };
    let root = places.codex_standalone();
    let releases = root.join("releases");
    let release = releases.join(name);
    let staging = releases.join(format!(".staging.{name}.{}", std::process::id()));
    std::fs::create_dir_all(&staging).map_err(failed(&staging))?;
    let packed = std::fs::File::open(archive).map_err(|e| Problem::new("file.read").arg("path", archive.display()).because(e))?;
    // Refuses entries that lead out of the folder.
    tar::Archive::new(flate2::read::GzDecoder::new(packed)).unpack(&staging).map_err(failed(&staging))?;
    if !staging.join("codex-package.json").exists() || !staging.join("bin").join(exe()).exists() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(Problem::new("codex.package_layout"));
    }
    if release.exists() {
        std::fs::remove_dir_all(&release).map_err(|e| Problem::new("file.delete").arg("path", release.display()).because(e))?;
    }
    std::fs::rename(&staging, &release).map_err(failed(&release))?;
    let current = root.join("current");
    link(&release, &current).map_err(failed(&current))?;
    // Says that this install follows the latest release: Codex keeps it up to date then.
    let marker = root.join("auto-update-version");
    std::fs::write(&marker, name).map_err(failed(&marker))?;
    // Windows: the folder points at the package's; macOS: the command in ~/.local/bin.
    let command = places.codex_command();
    let (from, to) = match cfg!(windows) {
        true => (current.join("bin"), command.parent().expect("a file in a folder").to_path_buf()),
        false => (current.join("bin").join(exe()), command.clone()),
    };
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder).map_err(failed(folder))?;
    }
    link(&from, &to).map_err(failed(&to))?;
    let folder = command.parent().expect("a file in a folder");
    if let Err(e) = super::path::ensure(folder) {
        log::warn!("cannot put {} on PATH: {e}", folder.display());
    }
    Ok(())
}

/// `link` leads to `to` from now on. Something of the user's in its place is left alone.
fn link(to: &Path, link: &Path) -> std::io::Result<()> {
    if let Ok(there) = link.symlink_metadata() {
        if std::fs::read_link(link).is_err() {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "something else is there"));
        }
        // A junction, and a link to a folder on Windows, go like an empty folder.
        if cfg!(windows) || there.is_dir() { std::fs::remove_dir(link)? } else { std::fs::remove_file(link)? }
    }
    #[cfg(unix)]
    return std::os::unix::fs::symlink(to, link);
    #[cfg(windows)]
    return junction(to, link);
    #[cfg(not(any(unix, windows)))]
    Err(std::io::ErrorKind::Unsupported.into())
}

/// A junction, as OpenAI's installer makes: a symbolic link takes rights most users do not have.
#[cfg(windows)]
fn junction(to: &Path, link: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // cmd's own quoting: a path has no double quote in it.
    let line = format!("/d /c mklink /J \"{}\" \"{}\"", link.display(), to.display());
    let output = Command::new("cmd.exe").raw_arg(line).creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).output()?;
    match output.status.success() {
        true => Ok(()),
        false => Err(std::io::Error::other(String::from_utf8_lossy(&output.stderr).trim().to_string())),
    }
}

pub(super) async fn uninstall(places: &Places, installation: &Installation) -> Result<(), Problem> {
    match installation.kind {
        Kind::Native => uninstall_command_line(places),
        Kind::Desktop if cfg!(windows) => {
            let mut command = Command::new("powershell.exe");
            let script = format!("$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'; Get-AppxPackage -Name {PACKAGE} | Remove-AppxPackage");
            command.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
            run(command, REMOVE_TIMEOUT).await.map(|_| ())
        }
        _ => remove_all(&installation.removes.iter().map(PathBuf::from).collect::<Vec<_>>()),
    }
}

/// The program goes first: while Codex runs, Windows refuses that, and then nothing has changed
/// yet. (It would let the folder around it be renamed.)
fn uninstall_command_line(places: &Places) -> Result<(), Problem> {
    let root = places.codex_standalone();
    let program = root.join("current").join("bin").join(exe());
    match std::fs::remove_file(&program) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) if super::in_use(&e) => return Err(Problem::new("codex.running")),
        Err(e) => return Err(Problem::new("file.delete").arg("path", program.display()).because(e)),
    }
    let command = places.codex_command();
    if cfg!(windows) {
        let folder = command.parent().expect("a file in a folder");
        if std::fs::read_link(folder).is_ok() {
            let _ = std::fs::remove_dir(folder); // the junction, not what it led to
        }
    } else {
        let _ = std::fs::remove_file(&command);
    }
    remove_all(&[root])
}

/// Codex in OpenAI's desktop app on a Mac: a package of its own in the bundle (26.1215), or the
/// program itself (older ones).
pub(super) fn in_bundle(app: &Path) -> Option<PathBuf> {
    let resources = app.join("Contents").join("Resources");
    [resources.join("codex-cli").join("bin").join("codex"), resources.join("codex")].into_iter().find(|program| program.is_file())
}

/// The program of an installation.
fn program(installation: &Installation) -> Option<PathBuf> {
    let path = PathBuf::from(&installation.path);
    let program = match installation.kind {
        Kind::Desktop if cfg!(windows) => path.join("app").join("resources").join(exe()),
        Kind::Desktop => in_bundle(&path)?,
        // bin/windows-x86_64/codex.exe
        Kind::Extension => std::fs::read_dir(path.join("bin")).ok()?.flatten().map(|e| e.path().join(exe())).find(|p| p.exists())?,
        _ => path,
    };
    program.exists().then_some(program)
}

/// What Codex has of its own, for the routing. Runs Codex where its files do not tell: not for
/// an async thread.
pub fn codex_own(places: &Places) -> CodexOwn {
    let engines: Vec<PathBuf> = detect(Client::Codex, places).iter().filter_map(program).collect();
    let login = codex_login().unwrap_or_else(|| engines.first().map_or(CodexLogin::Unsure, |engine| login_said(ask(engine, &["login", "status"], None))));
    let bundled = if login == CodexLogin::ApiKey { bundled_models(&engines) } else { None };
    CodexOwn::new(login, bundled, engines)
}

/// Run an installed Codex for an answer: whether it went well, its output and its errors. None:
/// it could not be run, or took too long.
fn ask(engine: &Path, args: &[&str], home: Option<&Path>) -> Option<(bool, String, String)> {
    let mut command = Command::new(engine);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(home) = home {
        command.env("CODEX_HOME", home);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            log::warn!("cannot run {} ({e})", engine.display());
            return None;
        }
    };
    // Read while it runs: its model list is larger than a pipe holds.
    fn reader(pipe: Option<impl std::io::Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    }
    let (out, err) = (reader(child.stdout.take()), reader(child.stderr.take()));
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < ASK_TIMEOUT => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                log::warn!("{} {} did not answer", engine.display(), args.join(" "));
                return None;
            }
        }
    };
    let text = |bytes: std::thread::JoinHandle<Vec<u8>>| String::from_utf8_lossy(&bytes.join().unwrap_or_default()).into_owned();
    Some((status.success(), text(out), text(err)))
}

/// Why `engine` cannot read the model list in `catalog` (None: it can, or it could not be
/// asked). Tried in an empty folder of its own, not in the user's.
pub fn codex_refuses(engine: &Path, catalog: &Path) -> Option<String> {
    let home = std::env::temp_dir().join(format!("tachyon-codex-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&home).ok()?;
    let config = toml::to_string(&serde_json::json!({"model_catalog_json": catalog.display().to_string()})).ok()?;
    let asked = std::fs::write(home.join("config.toml"), config).ok().and_then(|()| ask(engine, &["debug", "models"], Some(&home)));
    let _ = std::fs::remove_dir_all(&home);
    let (ok, _, errors) = asked?;
    // Only what it says about the list counts: an old Codex has no such command.
    (!ok && errors.contains("model_catalog_json")).then(|| super::last_lines(&errors, 2))
}

/// The model list the oldest of the installed Codexes comes with: a newer one reads an older
/// one's list, but not the other way round.
fn bundled_models(engines: &[PathBuf]) -> Option<String> {
    let version = |engine: &PathBuf| {
        let (_, out, _) = ask(engine, &["--version"], None)?;
        semver::Version::parse(out.split_whitespace().last()?).ok()
    };
    let oldest = engines.iter().filter_map(|engine| Some((version(engine)?, engine))).min()?.1;
    let (ok, list, errors) = ask(oldest, &["debug", "models", "--bundled"], None)?;
    if !ok {
        log::warn!("{} does not list its models: {}", oldest.display(), super::last_lines(&errors, 2));
    }
    ok.then_some(list)
}

/// The login in what `codex login status` answered (see `ask`).
fn login_said(answer: Option<(bool, String, String)>) -> CodexLogin {
    // "Logged in using ChatGPT", "Logged in using an API key - sk-…": never logged.
    let Some((ok, out, err)) = answer else { return CodexLogin::Unsure };
    let said = format!("{out}{err}").to_lowercase();
    match said.contains("logged in") {
        _ if said.contains("not logged in") => CodexLogin::None, // and it ends with an error
        true if ok && said.contains("api key") => CodexLogin::ApiKey,
        true if ok => CodexLogin::ChatGpt,
        _ => CodexLogin::Unsure,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_names_its_version_and_digest() {
        let sha = "8de841b1c6a3615a95f573ea20825d8b1f7f3c545a8dc6ebc5c1e0fcb0c1cf16";
        let text = format!(r#"{{"tag_name": "rust-v0.179.0", "assets": [{{"name": "p.tar.gz", "digest": "sha256:{sha}"}}, {{"name": "q", "digest": null}}]}}"#);
        assert_eq!(release(&text, "p.tar.gz").unwrap(), ("0.179.0".into(), sha.into()));
        assert!(release(&text, "q").is_err());
        assert!(release(&text.replace("rust-v0.179.0", "../x"), "p.tar.gz").is_err());
        assert!(release("<html>", "p.tar.gz").is_err());
    }

    #[test]
    fn a_codex_that_does_not_say_is_not_logged_out() {
        let said = |ok: bool, text: &str| login_said(Some((ok, String::new(), text.to_string())));
        assert_eq!(said(true, "Logged in using ChatGPT\n"), CodexLogin::ChatGpt);
        assert_eq!(said(true, "Logged in using an API key - sk-x\n"), CodexLogin::ApiKey);
        assert_eq!(said(false, "Not logged in\n"), CodexLogin::None);
        assert_eq!(said(false, "Error loading configuration"), CodexLogin::Unsure);
        assert_eq!(login_said(None), CodexLogin::Unsure);
    }

    /// A package like OpenAI's.
    fn package(file: &Path, names: &[&str]) {
        let packed = flate2::write::GzEncoder::new(std::fs::File::create(file).unwrap(), flate2::Compression::fast());
        let mut archive = tar::Builder::new(packed);
        for name in names {
            let mut header = tar::Header::new_gnu();
            header.set_size(name.len() as u64);
            header.set_mode(0o755);
            archive.append_data(&mut header, name, name.as_bytes()).unwrap();
        }
        archive.into_inner().unwrap().finish().unwrap();
    }

    #[test]
    fn a_package_replaces_another_and_goes_again() {
        let root = crate::testing::temp_dir("codex");
        let places = Places::under(&root);
        let archive = root.join("p.tar.gz");
        let inside = format!("bin/{}", exe());
        // path::ensure is told a folder that is nobody's: the test must not change the PATH.
        let place = |name: &str| {
            let standalone = places.codex_standalone();
            let release = standalone.join("releases").join(name);
            std::fs::create_dir_all(&release).unwrap();
            let packed = std::fs::File::open(&archive).unwrap();
            tar::Archive::new(flate2::read::GzDecoder::new(packed)).unpack(&release).unwrap();
            link(&release, &standalone.join("current")).unwrap();
        };
        package(&archive, &["codex-package.json", &inside]);
        place("0.178.0-x");
        place("0.179.0-x"); // the link moves on
        let current = places.codex_standalone().join("current");
        assert!(current.join("bin").join(exe()).exists());
        assert!(std::fs::read_link(&current).unwrap().ends_with("0.179.0-x"));
        // Something of the user's is not replaced.
        let theirs = root.join("theirs");
        std::fs::create_dir_all(&theirs).unwrap();
        assert!(link(&current, &theirs).is_err() && theirs.is_dir());

        std::fs::create_dir_all(&places.codex_dir).unwrap();
        std::fs::write(places.codex_dir.join("config.toml"), "").unwrap();
        #[cfg(windows)]
        {
            // A program that runs cannot be deleted: any will do for it.
            let program = current.join("bin").join(exe());
            std::fs::copy(r"C:\Windows\System32\PING.EXE", &program).unwrap();
            let mut running = Command::new(&program).args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
            assert_eq!(uninstall_command_line(&places).unwrap_err().key, "codex.running");
            assert!(program.exists() && current.exists(), "nothing has changed");
            running.kill().unwrap();
            running.wait().unwrap();
        }
        uninstall_command_line(&places).unwrap();
        assert!(!places.codex_standalone().exists() && places.codex_dir.join("config.toml").exists());
        uninstall_command_line(&places).unwrap(); // nothing left to do
        std::fs::remove_dir_all(&root).unwrap();
    }
}
