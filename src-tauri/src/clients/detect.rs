//! Finding the clients' installations: Claude Code's native install, commands on PATH (and in the
//! folders package managers use, which a GUI app's PATH may lack), editor extensions, and the
//! desktop apps of OpenCode and Codex (Windows: the registry; macOS: app bundles).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::places::Places;
use super::{codex, Installation, Kind};
use crate::routing::Client;

/// The editors whose extension folder may hold Claude Code or Codex: folder under ~, name, command.
const EDITORS: [(&str, &str, &str); 5] = [
    (".vscode", "VS Code", "code"),
    (".vscode-insiders", "VS Code Insiders", "code-insiders"),
    (".cursor", "Cursor", "cursor"),
    (".windsurf", "Windsurf", "windsurf"),
    (".kiro", "Kiro", "kiro"),
];
/// The extensions' ids, as an editor names their folders ("<id>-<version>-win32-x64").
const CLAUDE_EXTENSION: &str = "anthropic.claude-code";
const CODEX_EXTENSION: &str = "openai.chatgpt";
const CLAUDE_NPM: &str = "@anthropic-ai/claude-code";
const CODEX_NPM: &str = "@openai/codex";
const OPENCODE_NPM: &str = "opencode-ai";

/// An entry of Windows' installed apps, or Codex's package from the Store (see registry.rs);
/// empty elsewhere.
#[derive(Debug, Clone, Default)]
pub(super) struct UninstallEntry {
    /// Where the entry is, to see later whether it is gone.
    pub key: String,
    pub name: String,
    pub version: Option<String>,
    pub location: Option<String>,
    pub uninstall: Option<String>,
    pub quiet_uninstall: Option<String>,
}

fn uninstall_entries() -> Vec<UninstallEntry> {
    #[cfg(windows)]
    return super::registry::entries();
    #[cfg(not(windows))]
    Vec::new()
}

/// Kiro (the IDE or the CLI) is installed: it gets the MCP server too (routing/mcp.rs). Kiro is
/// not a client of its own: its agent only uses the models of the Kiro account, and Claude Code's
/// extension inside it is found as Claude Code.
pub fn kiro_installed(places: &Places) -> bool {
    kiro_installed_with(places, &uninstall_entries())
}

pub(super) fn kiro_installed_with(places: &Places, entries: &[UninstallEntry]) -> bool {
    // "Kiro" (the IDE) and "Kiro CLI" (its MSI); not another product whose name starts so.
    let kiro = |name: &str| {
        let name = name.trim().to_lowercase();
        name == "kiro" || name.strip_prefix("kiro").is_some_and(|rest| rest.starts_with([' ', '-', '(']))
    };
    if entries.iter().any(|e| kiro(&e.name)) {
        return true;
    }
    let mut files: Vec<PathBuf> = Vec::new();
    // The IDE's user install, in case PATH lacks its command (the CLI's MSI folder is in
    // places.path).
    files.extend(places.local_app_data.iter().map(|d| d.join("Programs").join("Kiro").join("Kiro.exe")));
    // macOS: the IDE and the CLI's app (its install script puts kiro-cli in ~/.local/bin too).
    for dir in &places.applications {
        files.push(dir.join("Kiro.app"));
        files.push(dir.join("Kiro CLI.app"));
    }
    // The IDE's shell command and the CLI.
    let names: &[&str] = if cfg!(windows) { &["kiro.cmd", "kiro.exe", "kiro-cli.exe"] } else { &["kiro", "kiro-cli"] };
    for dir in &places.path {
        files.extend(names.iter().map(|name| dir.join(name)));
    }
    files.iter().any(|f| f.exists())
}

/// How the client is installed (empty: not installed).
pub fn detect(client: Client, places: &Places) -> Vec<Installation> {
    detect_with(client, places, &uninstall_entries())
}

pub(super) fn detect_with(client: Client, places: &Places, entries: &[UninstallEntry]) -> Vec<Installation> {
    match client {
        Client::ClaudeCode => claude_code(places),
        Client::Codex => codex_installs(places, entries),
        Client::Opencode => opencode(places, entries),
    }
}

/// The config and history "delete them too" removes, as far as they exist.
pub fn data_paths(client: Client, places: &Places) -> Vec<PathBuf> {
    let paths = match client {
        Client::ClaudeCode => {
            let mut paths = vec![places.claude_dir.clone()];
            // In the home folder, or in $CLAUDE_CONFIG_DIR: then it goes with the folder.
            if !places.claude_json.starts_with(&places.claude_dir) {
                paths.push(places.claude_json.clone());
            }
            paths
        }
        // Its login, settings, conversations and memories.
        Client::Codex => vec![places.codex_dir.clone()],
        Client::Opencode => {
            let mut paths: Vec<PathBuf> =
                [&places.xdg_config, &places.xdg_data, &places.xdg_state, &places.xdg_cache].iter().map(|d| d.join("opencode")).collect();
            // The desktop app's own data: its old name, and those since 2.6 (2.6.7 on 2026-12-24: its
            // database and CLI, a cache, and in the local folder its browser engine).
            for base in [places.app_data.as_ref(), places.local_app_data.as_ref()].into_iter().flatten() {
                for name in ["ai.opencode.desktop", "rune-opencode.stable", "co.anomaly.opencode"] {
                    paths.push(base.join(name));
                }
            }
            if cfg!(target_os = "macos") {
                let library = places.home.join("Library");
                for sub in ["Application Support", "Caches", "Logs"] {
                    paths.push(library.join(sub).join("ai.opencode.desktop"));
                }
                // Its names since 2.6.
                for (sub, name) in [
                    ("Application Support", "rune-opencode.stable"),
                    ("Application Support", "co.anomaly.opencode"),
                    ("Caches", "rune-opencode.stable"),
                    ("Logs", "opencode-rune.stable"),
                ] {
                    paths.push(library.join(sub).join(name));
                }
            }
            paths
        }
    };
    paths.into_iter().filter(|p| p.exists()).collect()
}

/// The Claude desktop app is not looked for: its Code tab ignores the ANTHROPIC_BASE_URL in
/// settings.json, so routing does nothing for it.
fn claude_code(places: &Places) -> Vec<Installation> {
    let mut found = Vec::new();
    let launcher = places.claude_launcher();
    if launcher.exists() {
        let mut native = Installation::new(Kind::Native, &launcher);
        native.version = newest_version(&places.claude_share().join("versions"));
        native.removes = existing(&[launcher.clone(), places.claude_share()]);
        found.push(native);
    }
    // A claude.exe in WindowsApps is the desktop app's (an alias of its MSIX package).
    let alias = places.local_app_data.as_ref().map(|d| d.join("Microsoft").join("WindowsApps"));
    let skip: Vec<PathBuf> = [Some(launcher), alias].into_iter().flatten().collect();
    found.extend(commands("claude", CLAUDE_NPM, places, &skip));
    found.extend(extensions(CLAUDE_EXTENSION, places));
    found
}

fn codex_installs(places: &Places, entries: &[UninstallEntry]) -> Vec<Installation> {
    let mut found = Vec::new();
    let command = places.codex_command();
    let standalone = places.codex_standalone();
    // On a Mac ~/.local/bin/codex may be another one's.
    let native = command.exists() && (cfg!(windows) || std::fs::canonicalize(&command).is_ok_and(|to| key(&to).contains("/packages/standalone/")));
    if native {
        let mut installation = Installation::new(Kind::Native, &command);
        installation.version = package_version(&standalone.join("current").join("codex-package.json"));
        let commands = if cfg!(windows) { command.parent().map(Path::to_path_buf).unwrap_or_default() } else { command.clone() };
        installation.removes = existing(&[commands, standalone]);
        found.push(installation);
    }
    found.extend(codex_desktop(places, entries));
    let skip: Vec<PathBuf> = if native { vec![command] } else { Vec::new() };
    found.extend(commands("codex", CODEX_NPM, places, &skip));
    found.extend(extensions(CODEX_EXTENSION, places));
    found
}

/// The desktop app with Codex in it, OpenAI's ChatGPT app: its package (Windows), or its bundle
/// (macOS; an older ChatGPT app has no Codex).
fn codex_desktop(places: &Places, entries: &[UninstallEntry]) -> Vec<Installation> {
    let mut found = Vec::new();
    for entry in entries.iter().filter(|e| e.name == codex::PACKAGE) {
        let Some(folder) = &entry.location else { continue };
        let mut installation = Installation::new(Kind::Desktop, Path::new(folder));
        installation.version = entry.version.clone();
        installation.removes = vec![folder.clone()];
        found.push(installation);
    }
    for app in places.applications.iter().flat_map(|dir| ["ChatGPT.app", "Codex.app"].map(|name| dir.join(name))) {
        if codex::in_bundle(&app).is_some() {
            let mut installation = Installation::new(Kind::Desktop, &app);
            installation.version = bundle_version(&app);
            installation.removes = vec![app.display().to_string()];
            found.push(installation);
        }
    }
    found
}

fn opencode(places: &Places, entries: &[UninstallEntry]) -> Vec<Installation> {
    let desktop = opencode_desktop(places, entries);
    // A command inside the desktop app's folder belongs to the app.
    let skip: Vec<PathBuf> = desktop.iter().map(|d| PathBuf::from(&d.path)).collect();
    let mut found = desktop;
    found.extend(commands("opencode", OPENCODE_NPM, places, &skip));
    found
}

/// The `name` commands on PATH and in the package managers' folders, one per file; none under
/// `skip` (files or folders).
fn commands(name: &str, npm_package: &str, places: &Places, skip: &[PathBuf]) -> Vec<Installation> {
    let files: &[String] =
        &if cfg!(windows) { vec![format!("{name}.exe"), format!("{name}.cmd")] } else { vec![name.to_string()] };
    let skip: Vec<String> = skip.iter().map(|p| key(p)).collect();
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for dir in &places.path {
        if !seen.insert(key(dir)) {
            continue;
        }
        for file in files {
            let path = dir.join(file);
            let path_key = key(&path);
            if !path.is_file() || skip.iter().any(|s| path_key == *s || path_key.starts_with(&format!("{s}/"))) {
                continue;
            }
            let (kind, version) = classify(&path, npm_package);
            let mut installation = Installation::new(kind, &path);
            installation.version = version;
            installation.command = uninstall_command(name, kind).map(String::from);
            found.push(installation);
        }
    }
    // A command is often in a folder twice under two names (claude.exe and claude.cmd are
    // different files, though): keep one per kind, the first.
    let mut kinds = HashSet::new();
    found.retain(|i| i.kind == Kind::Other || kinds.insert(i.kind));
    found
}

/// A path for comparisons: forward slashes, no trailing one, lowercase on Windows.
fn key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_string();
    if cfg!(windows) { text.to_lowercase() } else { text }
}

/// Which package manager a command belongs to, and the package's version when it shows.
fn classify(path: &Path, npm_package: &str) -> (Kind, Option<String>) {
    // macOS / Linux: the command is a symlink into the package manager's folders.
    let resolved = if cfg!(unix) { std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()) } else { path.to_path_buf() };
    let text = key(&resolved).to_lowercase();
    // npm puts a shim next to node_modules (Windows) or a link into lib/node_modules.
    let npm_dir = path.parent().map(|d| d.join("node_modules").join(npm_package)).filter(|d| d.is_dir());
    let npm_dir = npm_dir.or_else(|| path.parent()?.parent().map(|d| d.join("lib").join("node_modules").join(npm_package)).filter(|d| d.is_dir()));
    if npm_dir.is_some() || text.contains("/node_modules/") {
        let version = npm_dir.and_then(|d| package_version(&d.join("package.json")));
        return (Kind::Npm, version);
    }
    let kind = if text.contains("/microsoft/winget/") {
        Kind::Winget
    } else if text.contains("/scoop/") {
        Kind::Scoop
    } else if text.contains("/chocolatey/") {
        Kind::Chocolatey
    } else if text.contains("/caskroom/") || text.contains("/cellar/") || text.starts_with("/opt/homebrew/") || text.contains("/linuxbrew/") {
        Kind::Homebrew
    } else if text.contains("/.opencode/bin/") {
        Kind::Script
    } else {
        Kind::Other
    };
    (kind, None)
}

fn package_version(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    let data: serde_json::Value = serde_json::from_str(&text).ok()?;
    data["version"].as_str().map(String::from)
}

/// The command that uninstalls a client installed some way the app does not uninstall itself.
fn uninstall_command(name: &str, kind: Kind) -> Option<&'static str> {
    let claude = name == "claude";
    if name == "codex" {
        return Some(match kind {
            Kind::Npm => "npm uninstall -g @openai/codex",
            Kind::Winget => "winget uninstall OpenAI.Codex",
            Kind::Homebrew => "brew uninstall --cask codex",
            _ => return None,
        });
    }
    Some(match kind {
        Kind::Npm if claude => "npm uninstall -g @anthropic-ai/claude-code",
        Kind::Npm => "npm uninstall -g opencode-ai",
        Kind::Winget if claude => "winget uninstall Anthropic.ClaudeCode",
        Kind::Homebrew if claude => "brew uninstall --cask claude-code",
        Kind::Homebrew => "brew uninstall opencode",
        Kind::Scoop if !claude => "scoop uninstall opencode",
        Kind::Chocolatey if !claude => "choco uninstall opencode",
        Kind::Script => "rm -rf ~/.opencode",
        _ => return None,
    })
}

/// The newest version among the names in `dir` (Claude Code keeps a file per version).
fn newest_version(dir: &Path) -> Option<String> {
    let names = std::fs::read_dir(dir).ok()?.flatten().filter_map(|e| e.file_name().into_string().ok());
    names.filter_map(|name| Some((semver::Version::parse(&name).ok()?, name))).max().map(|(_, name)| name)
}

/// The extension `id` in each editor that has it (the newest version; VS Code keeps an
/// uninstalled one until it restarts, listed in .obsolete).
fn extensions(id: &str, places: &Places) -> Vec<Installation> {
    let prefix = format!("{id}-");
    let mut found = Vec::new();
    for (folder, editor, cli) in EDITORS {
        let dir = places.home.join(folder).join("extensions");
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let obsolete: serde_json::Value = std::fs::read_to_string(dir.join(".obsolete"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let newest = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| name.starts_with(&prefix) && obsolete.get(name).is_none())
            .filter_map(|name| {
                // anthropic.claude-code-2.1.314-win32-x64
                let version = name[prefix.len()..].split('-').next()?.to_string();
                Some((semver::Version::parse(&version).ok()?, version, name))
            })
            .max();
        if let Some((_, version, name)) = newest {
            let mut installation = Installation::new(Kind::Extension, &dir.join(name));
            installation.version = Some(version);
            installation.editor = Some(editor.into());
            installation.command = Some(format!("{cli} --uninstall-extension {id}"));
            found.push(installation);
        }
    }
    found
}

/// The OpenCode desktop app: its uninstall entry (Windows) or OpenCode*.app (macOS).
fn opencode_desktop(places: &Places, entries: &[UninstallEntry]) -> Vec<Installation> {
    let mut found = Vec::new();
    for entry in entries.iter().filter(|e| e.name.to_lowercase().starts_with("opencode")) {
        let uninstaller = entry.quiet_uninstall.clone().or_else(|| entry.uninstall.as_ref().map(|u| format!("{u} /S")));
        let folder = entry.location.clone().filter(|l| !l.is_empty()).or_else(|| {
            let exe = program_of(entry.uninstall.as_deref()?)?;
            Some(Path::new(&exe).parent()?.display().to_string())
        });
        let Some(folder) = folder else { continue };
        let mut installation = Installation::new(Kind::Desktop, Path::new(&folder));
        installation.version = entry.version.clone().or_else(|| entry.name.split_whitespace().nth(1).map(String::from));
        installation.removable = uninstaller.is_some();
        // The updater's copy of the installer (some 260 MB) outlives the app's own uninstaller.
        let updater = places.local_app_data.as_ref().map(|d| d.join("@opencodedesktop-updater"));
        // Its folder, unless the entry names some wider one (its uninstaller deletes it anyway).
        let own = Some(PathBuf::from(&folder)).filter(|f| f.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains("opencode")));
        installation.removes = existing(&[own, updater].into_iter().flatten().collect::<Vec<_>>());
        installation.uninstaller = uninstaller;
        installation.key = Some(entry.key.clone());
        found.push(installation);
    }
    for dir in &places.applications {
        let Ok(apps) = std::fs::read_dir(dir) else { continue };
        for app in apps.flatten() {
            let name = app.file_name().to_string_lossy().to_string();
            if name.starts_with("OpenCode") && name.ends_with(".app") {
                let mut installation = Installation::new(Kind::Desktop, &app.path());
                installation.version = bundle_version(&app.path());
                installation.removes = vec![app.path().display().to_string()];
                found.push(installation);
            }
        }
    }
    found
}

fn existing(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().filter(|p| p.exists()).map(|p| p.display().to_string()).collect()
}

/// CFBundleShortVersionString of an app bundle with an XML Info.plist.
fn bundle_version(app: &Path) -> Option<String> {
    let plist = std::fs::read_to_string(app.join("Contents").join("Info.plist")).ok()?;
    let re = regex::Regex::new(r"<key>CFBundleShortVersionString</key>\s*<string>([^<]+)</string>").ok()?;
    Some(re.captures(&plist)?[1].trim().to_string())
}

/// The program of a command line: the quoted first part, else up to ".exe".
pub(super) fn program_of(command: &str) -> Option<String> {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        return rest.split('"').next().map(String::from);
    }
    let lower = command.to_ascii_lowercase(); // same byte offsets as `command`
    let end = lower.find(".exe").map(|i| i + 4).unwrap_or(command.find(' ').unwrap_or(command.len()));
    Some(command[..end].to_string()).filter(|p| !p.is_empty())
}

#[cfg(test)]
mod tests;
