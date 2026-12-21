use super::*;

struct Scratch {
    root: PathBuf,
    places: Places,
}

impl Scratch {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("tta-detect-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let places = Places::under(&root);
        Self { root, places }
    }

    fn put(&self, path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn exe(name: &str) -> String {
        format!("{name}{}", std::env::consts::EXE_SUFFIX)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn kinds(found: &[Installation]) -> Vec<Kind> {
    found.iter().map(|i| i.kind).collect()
}

#[test]
fn nothing_installed() {
    let s = Scratch::new();
    assert!(detect_with(Client::ClaudeCode, &s.places, &[]).is_empty());
    assert!(detect_with(Client::Opencode, &s.places, &[]).is_empty());
    assert!(data_paths(Client::ClaudeCode, &s.places).is_empty());
}

#[test]
fn native_claude_code_with_its_newest_version() {
    let s = Scratch::new();
    s.put(&s.places.claude_launcher(), "");
    for v in ["2.1.9", "2.1.10", "junk"] {
        s.put(&s.places.claude_share().join("versions").join(v), "");
    }
    // The launcher's folder is on PATH too: still one installation.
    let mut places = s.places.clone();
    places.path.push(places.home.join(".local").join("bin"));
    let found = detect_with(Client::ClaudeCode, &places, &[]);
    assert_eq!(kinds(&found), [Kind::Native]);
    assert_eq!(found[0].version.as_deref(), Some("2.1.10"));
    let removes = [places.claude_launcher(), places.claude_share()].map(|p| p.display().to_string());
    assert_eq!(found[0].removes, removes);
    assert!(found[0].removable && found[0].command.is_none());
}

#[test]
fn npm_installs_are_told_by_their_package() {
    let s = Scratch::new();
    let bin = s.root.join("bin");
    let shim = if cfg!(windows) { "opencode.cmd" } else { "opencode" };
    s.put(&bin.join(shim), "");
    s.put(&bin.join("node_modules").join("opencode-ai").join("package.json"), r#"{"version": "2.2.5"}"#);
    let found = detect_with(Client::Opencode, &s.places, &[]);
    assert_eq!(kinds(&found), [Kind::Npm]);
    assert_eq!(found[0].version.as_deref(), Some("2.2.5"));
    assert_eq!(found[0].command.as_deref(), Some("npm uninstall -g opencode-ai"));
    assert!(!found[0].removable);
}

#[test]
fn package_managers_by_folder() {
    let p = |text: &str| classify(Path::new(text), CLAUDE_NPM).0;
    assert_eq!(p("C:/Users/u/AppData/Local/Microsoft/WinGet/Links/claude.exe"), Kind::Winget);
    assert_eq!(p("C:/Users/u/scoop/shims/opencode.exe"), Kind::Scoop);
    assert_eq!(p("C:/ProgramData/chocolatey/bin/opencode.exe"), Kind::Chocolatey);
    assert_eq!(p("/opt/homebrew/bin/claude"), Kind::Homebrew);
    assert_eq!(p("/Users/u/.opencode/bin/opencode"), Kind::Script);
    assert_eq!(p("/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js"), Kind::Npm);
    assert_eq!(p("D:/tools/claude.exe"), Kind::Other);
    assert_eq!(uninstall_command("claude", Kind::Winget), Some("winget uninstall Anthropic.ClaudeCode"));
    assert_eq!(uninstall_command("opencode", Kind::Winget), None);
    assert_eq!(uninstall_command("claude", Kind::Other), None);
}

#[test]
fn editor_extensions_skip_obsolete_ones() {
    let s = Scratch::new();
    let ext = s.places.home.join(".vscode").join("extensions");
    for name in ["anthropic.claude-code-2.1.300-win32-x64", "anthropic.claude-code-2.1.314-win32-x64", "anthropic.claude-code-2.2.0-win32-x64"] {
        std::fs::create_dir_all(ext.join(name)).unwrap();
    }
    std::fs::create_dir_all(ext.join("ms-python.python-2026.1.0")).unwrap();
    s.put(&ext.join(".obsolete"), r#"{"anthropic.claude-code-2.2.0-win32-x64": true}"#);
    let found = detect_with(Client::ClaudeCode, &s.places, &[]);
    assert_eq!(kinds(&found), [Kind::Extension]);
    assert_eq!(found[0].version.as_deref(), Some("2.1.314"));
    assert_eq!(found[0].editor.as_deref(), Some("VS Code"));
    assert_eq!(found[0].command.as_deref(), Some("code --uninstall-extension anthropic.claude-code"));
}

#[test]
fn claude_code_inside_kiro_counts_as_claude_code() {
    let s = Scratch::new();
    std::fs::create_dir_all(s.places.home.join(".kiro").join("extensions").join("anthropic.claude-code-2.1.320-universal")).unwrap();
    let found = detect_with(Client::ClaudeCode, &s.places, &[]);
    assert_eq!(kinds(&found), [Kind::Extension]);
    assert_eq!(found[0].editor.as_deref(), Some("Kiro"));
    assert_eq!(found[0].command.as_deref(), Some("kiro --uninstall-extension anthropic.claude-code"));
    // Kiro's own agent is not a client: the IDE alone is not Claude Code.
    let s = Scratch::new();
    s.put(&s.root.join("bin").join(if cfg!(windows) { "kiro.cmd" } else { "kiro" }), "");
    assert!(detect_with(Client::ClaudeCode, &s.places, &[]).is_empty());
}

#[test]
fn kiro_ide_or_cli_found_any_way() {
    let s = Scratch::new();
    assert!(!kiro_installed_with(&s.places, &[]));
    // The ~/.kiro folder alone (left behind by an uninstall) is not Kiro.
    std::fs::create_dir_all(s.places.home.join(".kiro").join("settings")).unwrap();
    assert!(!kiro_installed_with(&s.places, &[]));
    // The uninstall entry of the IDE or of the CLI's MSI.
    let entry = |name: &str| UninstallEntry { name: name.into(), ..Default::default() };
    assert!(kiro_installed_with(&s.places, &[entry("Kiro CLI")]));
    assert!(kiro_installed_with(&s.places, &[entry("Kiro")]));
    assert!(!kiro_installed_with(&s.places, &[entry("OpenCode 2.2.5")]));
    assert!(!kiro_installed_with(&s.places, &[entry("Kirokuro Viewer")]));
    // The IDE's user install.
    let ide = Scratch::new();
    ide.put(&ide.places.local_app_data.as_ref().unwrap().join("Programs").join("Kiro").join("Kiro.exe"), "");
    assert!(kiro_installed_with(&ide.places, &[]));
    // The CLI on PATH.
    let cli = Scratch::new();
    cli.put(&cli.root.join("bin").join(Scratch::exe("kiro-cli")), "");
    assert!(kiro_installed_with(&cli.places, &[]));
    // macOS apps.
    let app = Scratch::new();
    std::fs::create_dir_all(app.root.join("Applications").join("Kiro CLI.app")).unwrap();
    assert!(kiro_installed_with(&app.places, &[]));
}

#[test]
fn claude_desktop_counts_as_claude_code() {
    let s = Scratch::new();
    std::fs::create_dir_all(s.places.local_app_data.as_ref().unwrap().join("Packages").join("Claude_pzs8sxrjxfjjc")).unwrap();
    let found = detect_with(Client::ClaudeCode, &s.places, &[]);
    assert_eq!(kinds(&found), [Kind::ClaudeDesktop]);
    assert!(!found[0].removable && found[0].command.is_none());
}

#[test]
fn opencode_desktop_from_its_uninstall_entry() {
    let s = Scratch::new();
    let folder = s.places.local_app_data.as_ref().unwrap().join("Programs").join("OpenCode");
    let exe = folder.join(Scratch::exe("opencode"));
    s.put(&exe, "");
    let entry = UninstallEntry {
        key: "HKCU|64|{guid}".into(),
        name: "OpenCode 2.2.5".into(),
        publisher: Some("OpenCode".into()),
        version: None,
        location: None,
        uninstall: Some(format!("\"{}\" /currentuser", folder.join("Uninstall OpenCode.exe").display())),
        quiet_uninstall: None,
    };
    // The app's own opencode command on PATH belongs to the app.
    let mut places = s.places.clone();
    places.path.push(folder.clone());
    let found = detect_with(Client::Opencode, &places, &[entry]);
    assert_eq!(kinds(&found), [Kind::Desktop]);
    assert_eq!(found[0].version.as_deref(), Some("2.2.5"));
    assert_eq!(found[0].path, folder.display().to_string());
    assert_eq!(found[0].removes, [folder.display().to_string()]); // no updater copy here
    assert!(found[0].removable);
    assert_eq!(found[0].uninstaller, Some(format!("\"{}\" /currentuser /S", folder.join("Uninstall OpenCode.exe").display())));
}

#[test]
fn opencode_app_bundle() {
    let s = Scratch::new();
    let app = s.root.join("Applications").join("OpenCode.app");
    let plist = "<dict><key>CFBundleShortVersionString</key>\n\t<string>2.2.5</string></dict>";
    s.put(&app.join("Contents").join("Info.plist"), plist);
    let found = detect_with(Client::Opencode, &s.places, &[]);
    assert_eq!(kinds(&found), [Kind::Desktop]);
    assert_eq!(found[0].version.as_deref(), Some("2.2.5"));
}

#[test]
fn data_to_delete() {
    let s = Scratch::new();
    s.put(&s.places.claude_dir.join("settings.json"), "{}");
    s.put(&s.places.home.join(".claude.json"), "{}");
    s.put(&s.places.xdg_config.join("opencode").join("opencode.jsonc"), "{}");
    std::fs::create_dir_all(s.places.xdg_data.join("opencode")).unwrap();
    let claude = data_paths(Client::ClaudeCode, &s.places);
    assert_eq!(claude, [s.places.claude_dir.clone(), s.places.home.join(".claude.json")]);
    let opencode = data_paths(Client::Opencode, &s.places);
    assert_eq!(opencode, [s.places.xdg_config.join("opencode"), s.places.xdg_data.join("opencode")]);
    // $CLAUDE_CONFIG_DIR keeps .claude.json inside.
    let mut places = s.places.clone();
    places.claude_dir = s.root.join("custom");
    places.claude_json = places.claude_dir.join(".claude.json");
    std::fs::create_dir_all(&places.claude_dir).unwrap();
    assert_eq!(data_paths(Client::ClaudeCode, &places), [places.claude_dir.clone()]);
}

#[test]
fn programs_of_command_lines() {
    assert_eq!(program_of(r#""C:\A B\Uninstall OpenCode.exe" /currentuser /S"#).as_deref(), Some(r"C:\A B\Uninstall OpenCode.exe"));
    assert_eq!(program_of(r"C:\A\uninstall.exe /S").as_deref(), Some(r"C:\A\uninstall.exe"));
    assert_eq!(program_of("").as_deref(), None);
    // Lower-casing this "İ" makes it a byte longer: the cut is made in the text as it is.
    assert_eq!(program_of("C:\\Users\\İlker\\Uninstall.EXE /S").as_deref(), Some("C:\\Users\\İlker\\Uninstall.EXE"));
}
