//! The OpenCode desktop app from opencode.ai's download links (always the latest version),
//! checked against the SHA-256 GitHub lists for the same file of the release when GitHub
//! answers (else HTTPS alone vouches for it). Windows runs the installer silently; macOS copies
//! the app out of the disk image into /Applications (else ~/Applications).
//!
//! Uninstalling runs the app's own uninstaller silently (Windows) or deletes the app bundle, and
//! the updater's copy of the installer the uninstaller leaves behind.

use crate::net::ThroughProxy;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use super::download::{self, is_sha256};
use super::{run, Installation, Report};
use crate::problem::Problem;

const DOWNLOAD: &str = "https://opencode.ai/download/latest";
const RELEASES_API: &str = "https://api.github.com/repos/anomalyco/opencode/releases/tags";
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);
/// The uninstaller copies itself away and returns at once: its entry going away says it is done.
const UNINSTALL_WAIT: Duration = Duration::from_secs(180);
const DIGEST_TIMEOUT: Duration = Duration::from_secs(30);

/// opencode.ai's download link name for this system.
pub(super) fn asset() -> Option<&'static str> {
    let arm = super::on_arm();
    match std::env::consts::OS {
        "windows" => Some(if arm { "windows-aarch64-nsis" } else { "windows-x64-nsis" }),
        "macos" => Some(if arm { "darwin-aarch64-dmg" } else { "darwin-x64-dmg" }),
        _ => None,
    }
}

/// The version and file name of a download link's target: .../files/bin/2.2.5/opencode-desktop-win-x64.exe.
fn release_file(url: &reqwest::Url) -> Option<(String, String)> {
    let segments: Vec<&str> = url.path_segments()?.collect();
    let [.., version, file] = segments.as_slice() else { return None };
    let ok_version = version.split('.').count() >= 3 && version.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    let ok_file = file.starts_with("opencode-desktop") && (file.ends_with(".exe") || file.ends_with(".dmg"));
    (ok_version && ok_file).then(|| (version.to_string(), file.to_string()))
}

/// The SHA-256 GitHub lists for `file` of release v`version` (None: the file has none).
async fn github_digest(http: reqwest::Client, version: String, file: String) -> Result<Option<String>, Problem> {
    let url = format!("{RELEASES_API}/v{version}");
    let response = http
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .timeout(DIGEST_TIMEOUT)
        .send_through_proxy()
        .await
        .map_err(|e| Problem::new("download.reach").arg("url", &url).because_chain(&e))?;
    if !response.status().is_success() {
        return Err(Problem::new("download.status").arg("url", &url).arg("status", response.status()));
    }
    let release: serde_json::Value = response.json().await.map_err(|e| Problem::new("download.read").arg("url", &url).because_chain(&e))?;
    Ok(digest_of(&release, &file))
}

fn digest_of(release: &serde_json::Value, file: &str) -> Option<String> {
    let asset = release["assets"].as_array()?.iter().find(|a| a["name"].as_str() == Some(file))?;
    let digest = asset["digest"].as_str()?.strip_prefix("sha256:")?;
    is_sha256(digest).then(|| digest.to_lowercase())
}

pub(super) async fn install(http: &reqwest::Client, work: &Path, report: &dyn Report) -> Result<String, Problem> {
    let asset = asset().ok_or_else(|| Problem::new("opencode.no_build"))?;
    let response = download::get(http, &format!("{DOWNLOAD}/{asset}")).await?;
    let (version, file) =
        release_file(response.url()).ok_or_else(|| Problem::new("opencode.download_address").arg("url", response.url()))?;
    log::info!("installing the OpenCode desktop app {version} ({file})");
    // Asked while the file downloads.
    let digest = tokio::spawn(github_digest(http.clone(), version.clone(), file.clone()));
    let dest = work.join(&file);
    let saved = download::save(response, &dest, None, report).await?;
    match digest.await.map_err(Problem::error)? {
        Ok(Some(expected)) if expected != saved.sha256 => {
            return Err(Problem::new("opencode.checksum").arg("file", &file).because(format!("SHA-256 {}, {expected} expected", saved.sha256)));
        }
        Ok(Some(_)) => log::info!("{file} matches the SHA-256 GitHub lists for it"),
        Ok(None) => log::warn!("GitHub lists no SHA-256 for {file} of OpenCode {version}; installing it unchecked"),
        Err(e) => log::warn!("cannot fetch the SHA-256 of {file} from GitHub ({e}); installing it unchecked"),
    }
    report.installing();
    if cfg!(windows) {
        let mut command = Command::new(&dest);
        command.arg("/S");
        run(command, INSTALL_TIMEOUT).await?;
    } else {
        install_app(&dest, work, None).await?;
    }
    Ok(version)
}

/// macOS: mount the disk image, copy the app out of it, unmount. `team`: only an app that this
/// team at Apple signed (nothing else vouches for the download).
pub(super) async fn install_app(dmg: &Path, work: &Path, team: Option<&str>) -> Result<(), Problem> {
    let mount = work.join("mount");
    std::fs::create_dir_all(&mount).map_err(|e| Problem::new("file.create").arg("path", mount.display()).because(e))?;
    let mut attach = Command::new("hdiutil");
    attach.args(["attach", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint"]).arg(&mount).arg(dmg);
    run(attach, Duration::from_secs(300)).await?;
    let copied = copy_app(&mount, team).await;
    let mut detach = Command::new("hdiutil");
    detach.args(["detach", "-force"]).arg(&mount);
    if let Err(e) = run(detach, Duration::from_secs(60)).await {
        log::warn!("cannot unmount {} ({e})", mount.display());
    }
    copied
}

async fn copy_app(mount: &Path, team: Option<&str>) -> Result<(), Problem> {
    let app = std::fs::read_dir(mount)
        .map_err(|e| Problem::new("file.read").arg("path", mount.display()).because(e))?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "app"))
        .ok_or_else(|| Problem::new("opencode.no_app"))?;
    let name = app.file_name().ok_or_else(|| Problem::new("opencode.no_app"))?.to_os_string();
    if let Some(team) = team {
        // Without a requirement any signature would do, one that names nobody included.
        let mut verify = Command::new("/usr/bin/codesign");
        verify.args(["--verify", "--deep", "--strict"]);
        verify.arg(format!("-R=anchor apple generic and certificate leaf[subject.OU] = \"{team}\"")).arg(&app);
        run(verify, Duration::from_secs(300)).await?;
    }
    let home = std::env::home_dir().ok_or_else(|| Problem::new("clients.no_home"))?;
    let mut last = Problem::new("opencode.no_app");
    for folder in [Path::new("/Applications").to_path_buf(), home.join("Applications")] {
        let target = folder.join(&name);
        let _ = std::fs::create_dir_all(&folder);
        if target.exists() && let Err(e) = std::fs::remove_dir_all(&target) {
            last = Problem::new("opencode.replace").arg("path", target.display()).because(e);
            continue;
        }
        let mut ditto = Command::new("ditto");
        ditto.arg(&app).arg(&target);
        match run(ditto, Duration::from_secs(300)).await {
            Ok(_) => {
                log::info!("copied {} to {}", name.to_string_lossy(), folder.display());
                return Ok(());
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// The copies OpenCode's uninstaller (2.6) makes of itself in the temporary folder, some 160 MB
/// each: rune-uninstall-<pid>.exe and .dll. Its own cleanup leaves them there (2.6.7).
fn uninstaller_copies(temp: &Path) -> Vec<std::path::PathBuf> {
    let is_copy = |name: &str| {
        let pid = name.strip_prefix("rune-uninstall-").and_then(|rest| rest.strip_suffix(".exe").or(rest.strip_suffix(".dll")));
        pid.is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()))
    };
    let entries = std::fs::read_dir(temp).into_iter().flatten().flatten();
    entries.filter(|entry| entry.file_name().to_str().is_some_and(is_copy)).map(|entry| entry.path()).collect()
}

pub(super) async fn uninstall(installation: &Installation) -> Result<(), Problem> {
    if cfg!(windows) {
        let line = installation.uninstaller.as_deref().ok_or_else(|| Problem::new("opencode.no_uninstaller"))?;
        let (program, args) = program_and_args(line).ok_or_else(|| Problem::new("opencode.uninstaller").arg("line", line))?;
        let mut command = Command::new(&program);
        command.args(&args);
        let before = uninstaller_copies(&std::env::temp_dir());
        run(command, INSTALL_TIMEOUT).await?;
        wait_until_gone(installation.key.as_deref()).await?;
        // Only the copies made just now: another app made with the same toolkit names its own alike.
        let mut copies = uninstaller_copies(&std::env::temp_dir());
        copies.retain(|copy| !before.contains(copy));
        // One that cannot be deleted is only a leftover (the log has it): OpenCode is uninstalled.
        let _ = tokio::task::spawn_blocking(move || super::remove_data(&copies, super::DATA_IN_USE)).await;
    }
    // macOS: the app bundle; Windows: what the uninstaller left.
    let paths: Vec<std::path::PathBuf> = installation.removes.iter().map(std::path::PathBuf::from).collect();
    super::remove_all(&paths)
}

/// The program and arguments of an uninstaller's command line. It is a silent one already
/// (detect.rs): how to say so is up to the program (`/S`; `--quiet` since OpenCode 2.6, which
/// refuses `/S`).
fn program_and_args(line: &str) -> Option<(String, Vec<String>)> {
    let program = app_shared::clients::detect::program_of(line)?;
    let rest = line.trim().trim_start_matches('"').get(program.len()..)?.trim_start_matches('"');
    Some((program, rest.split_whitespace().map(String::from).collect()))
}

#[cfg(windows)]
async fn wait_until_gone(key: Option<&str>) -> Result<(), Problem> {
    let Some(key) = key else { return Ok(()) };
    let start = Instant::now();
    while app_shared::clients::registry::exists(key) {
        if start.elapsed() > UNINSTALL_WAIT {
            return Err(Problem::new("opencode.uninstall_unfinished"));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Ok(())
}

#[cfg(not(windows))]
async fn wait_until_gone(_key: Option<&str>) -> Result<(), Problem> {
    let _ = (Instant::now(), UNINSTALL_WAIT);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn copies_of_the_uninstaller_are_known_by_their_names() {
        let temp = std::env::temp_dir().join(format!("tta-opencode-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp).unwrap();
        for name in ["rune-uninstall-34568.exe", "rune-uninstall-34568.dll", "rune-uninstall-.exe", "rune-uninstall-notes.dll", "rune-uninstall-1.txt", "other.exe"] {
            std::fs::write(temp.join(name), "x").unwrap();
        }
        let mut copies = uninstaller_copies(&temp);
        copies.sort();
        assert_eq!(copies, [temp.join("rune-uninstall-34568.dll"), temp.join("rune-uninstall-34568.exe")]);
        std::fs::remove_dir_all(&temp).unwrap();
        assert!(uninstaller_copies(&temp).is_empty());
    }

    #[test]
    fn download_targets() {
        let url = reqwest::Url::parse("https://opencode.ai/files/bin/2.2.5/opencode-desktop-win-x64.exe").unwrap();
        assert_eq!(release_file(&url), Some(("2.2.5".into(), "opencode-desktop-win-x64.exe".into())));
        let page = reqwest::Url::parse("https://opencode.ai/download").unwrap();
        assert_eq!(release_file(&page), None);
        let other = reqwest::Url::parse("https://opencode.ai/files/bin/2.2.5/readme.txt").unwrap();
        assert_eq!(release_file(&other), None);
    }

    #[test]
    fn digests_from_the_release() {
        let sha = "634cd9b3b0e6dea71285dc4ed98d54d6617721d5e302bc8c8661fc957c321cc8";
        let release = json!({"assets": [
            {"name": "opencode-desktop-win-x64.exe", "digest": format!("sha256:{sha}")},
            {"name": "opencode-desktop-mac-arm64.dmg", "digest": null},
        ]});
        assert_eq!(digest_of(&release, "opencode-desktop-win-x64.exe").as_deref(), Some(sha));
        assert_eq!(digest_of(&release, "opencode-desktop-mac-arm64.dmg"), None);
        assert_eq!(digest_of(&release, "missing.exe"), None);
    }

    #[test]
    fn uninstallers_run_as_registered() {
        // 2.6.7: another argument is an error to it.
        let (program, args) = program_and_args(r#""C:\A B\opencode-desktop.exe" --uninstall --quiet"#).unwrap();
        assert_eq!(program, r"C:\A B\opencode-desktop.exe");
        assert_eq!(args, ["--uninstall", "--quiet"]);
        let (program, args) = program_and_args(r"C:\A\uninstall.exe /currentuser /S").unwrap();
        assert_eq!((program.as_str(), args), (r"C:\A\uninstall.exe", vec!["/currentuser".to_string(), "/S".into()]));
    }
}
