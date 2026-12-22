//! Where the clients (and Kiro) may be: the home folder, PATH plus the folders package managers
//! put commands in, the app data folders, and the XDG folders OpenCode uses.

use std::path::{Path, PathBuf};

use crate::routing::{claude_config_dir, claude_json, codex_home, env_dir, xdg_config_home};

/// Where to look; tests use a scratch folder.
#[derive(Debug, Clone)]
pub struct Places {
    pub home: PathBuf,
    /// PATH, then the usual command folders of package managers.
    pub path: Vec<PathBuf>,
    /// %LOCALAPPDATA% and %APPDATA% (Windows).
    pub local_app_data: Option<PathBuf>,
    pub app_data: Option<PathBuf>,
    /// Folders with app bundles (macOS: /Applications, ~/Applications).
    pub applications: Vec<PathBuf>,
    /// Claude Code's config folder and its .claude.json, where routing looks for them
    /// (routing/claude.rs).
    pub claude_dir: PathBuf,
    pub claude_json: PathBuf,
    /// Codex's folder (routing/codex.rs).
    pub codex_dir: PathBuf,
    /// $XDG_CONFIG_HOME, $XDG_DATA_HOME, $XDG_STATE_HOME, $XDG_CACHE_HOME or their defaults
    /// under ~ (OpenCode uses them on Windows and macOS too).
    pub xdg_config: PathBuf,
    pub xdg_data: PathBuf,
    pub xdg_state: PathBuf,
    pub xdg_cache: PathBuf,
}

impl Places {
    /// The user's real folders (None if the home folder is unknown).
    pub fn for_user() -> Option<Places> {
        let home = std::env::home_dir()?;
        let local_app_data = env_dir("LOCALAPPDATA");
        let app_data = env_dir("APPDATA");
        // Debug builds: TACHYON_CLIENTS_PATH stands in for PATH (the app's and the saved one), so
        // a test can start from "not installed" on a computer that has the clients.
        let test_path = std::env::var_os("TACHYON_CLIENTS_PATH").filter(|_| cfg!(debug_assertions));
        let mut path: Vec<PathBuf> = match test_path {
            Some(test_path) => std::env::split_paths(&test_path).collect(),
            None => {
                let path: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
                // The PATH saved now: an installer may have changed it since the app started.
                #[cfg(windows)]
                let path: Vec<PathBuf> = path.into_iter().chain(super::registry::path_dirs()).collect();
                path
            }
        };
        path.extend(command_dirs(&home, local_app_data.as_deref(), app_data.as_deref()));
        let applications =
            if cfg!(target_os = "macos") { vec![PathBuf::from("/Applications"), home.join("Applications")] } else { Vec::new() };
        Some(Places {
            path,
            local_app_data,
            app_data,
            applications,
            claude_dir: claude_config_dir()?,
            claude_json: claude_json()?,
            codex_dir: codex_home()?,
            xdg_config: xdg_config_home()?,
            xdg_data: env_dir("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local").join("share")),
            xdg_state: env_dir("XDG_STATE_HOME").unwrap_or_else(|| home.join(".local").join("state")),
            xdg_cache: env_dir("XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache")),
            home,
        })
    }

    /// Everything under one folder (tests).
    #[cfg(test)]
    pub fn under(root: &Path) -> Places {
        let home = root.join("home");
        Places {
            path: vec![root.join("bin")],
            local_app_data: Some(home.join("AppData").join("Local")),
            app_data: Some(home.join("AppData").join("Roaming")),
            applications: vec![root.join("Applications")],
            claude_dir: home.join(".claude"),
            claude_json: home.join(".claude.json"),
            codex_dir: home.join(".codex"),
            xdg_config: home.join(".config"),
            xdg_data: home.join(".local").join("share"),
            xdg_state: home.join(".local").join("state"),
            xdg_cache: home.join(".cache"),
            home,
        }
    }

    /// Claude Code's native launcher (~/.local/bin/claude).
    pub(super) fn claude_launcher(&self) -> PathBuf {
        self.home.join(".local").join("bin").join(format!("claude{}", std::env::consts::EXE_SUFFIX))
    }

    /// Where Codex's own installer puts its releases.
    pub(super) fn codex_standalone(&self) -> PathBuf {
        self.codex_dir.join("packages").join("standalone")
    }

    /// The command of such an install: in a folder of its own on Windows, else in ~/.local/bin.
    pub(super) fn codex_command(&self) -> PathBuf {
        let folder = match &self.local_app_data {
            Some(local) if cfg!(windows) => local.join("Programs").join("OpenAI").join("Codex").join("bin"),
            _ => self.home.join(".local").join("bin"),
        };
        folder.join(super::codex::exe())
    }

    /// Claude Code's native versions (~/.local/share/claude: always under ~, not $XDG_DATA_HOME).
    pub(super) fn claude_share(&self) -> PathBuf {
        self.home.join(".local").join("share").join("claude")
    }
}

/// Where package managers put commands, for a PATH that lacks them (a macOS app gets only the
/// system's) or that is older than the install.
fn command_dirs(home: &Path, local_app_data: Option<&Path>, app_data: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = vec![home.join(".local").join("bin"), home.join(".opencode").join("bin"), home.join(".bun").join("bin")];
    if cfg!(windows) {
        dirs.extend(app_data.map(|d| d.join("npm")));
        dirs.extend(local_app_data.map(|d| d.join("Microsoft").join("WinGet").join("Links")));
        dirs.push(home.join("scoop").join("shims"));
        dirs.extend(env_dir("ProgramData").map(|d| d.join("chocolatey").join("bin")));
        // Kiro CLI's MSI (detect.rs: kiro_installed).
        dirs.extend(env_dir("ProgramFiles").map(|d| d.join("Kiro-Cli")));
    } else {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/home/linuxbrew/.linuxbrew/bin"].map(PathBuf::from));
        dirs.push(home.join(".npm-global").join("bin"));
    }
    dirs
}
