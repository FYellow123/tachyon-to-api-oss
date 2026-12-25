// Build the installers, with the knowledge library in them:
//
//   npm run installer                           both apps
//   npm run installer -- knowledge-mcp      one of them (or tachyon-to-api)
//   npm run installer -- [app] --signed --target universal-apple-darwin
//
// --signed: a release, with what the updater needs (each app's tauri.release.conf.json; wants the
// signing key). The rest goes to `tauri build`. They end up in target/[<target>/]release/bundle/. Windows: an
// installer each, into one folder (scripts/installer/hooks.nsh). macOS: one disk image with both
// apps (only when both are built).

import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { appOf, APPS, fail, ROOT, SHARED_DATA, SHARED_FOLDER, versionOf, withCargo } from "./apps.mjs";

const args = process.argv.slice(2);
// Before `tauri build` builds (beforeBuildCommand): run by itself it would make an installer
// without the library, and an app that cannot search.
if (args[0] === "--check") {
  if (process.env.TTA_INSTALLER) process.exit(0);
  fail("build installers with: npm run installer");
}
const names = args[0] && !args[0].startsWith("--") ? [appOf(args.shift()).name] : Object.keys(APPS);
const env = { ...withCargo(), TTA_INSTALLER: "1" };
const target = args.includes("--target") ? args[args.indexOf("--target") + 1] : null;
const node = (cwd, ...argv) => execFileSync(process.execPath, argv, { cwd: join(ROOT, cwd), env, stdio: "inherit" });
const more = args.flatMap((arg) => (arg === "--signed" ? ["--config", "src-tauri/tauri.release.conf.json"] : [arg]));

node(".", join(ROOT, "scripts", "library.mjs"), "--release", ...(target ? ["--target", target] : []));
const library = (file) => join(ROOT, "target", "library", file);
mkdirSync(library(""), { recursive: true });

/// What goes into the bundle besides the program. Only here, not in tauri.conf.json: tauri's build
/// script wants what is bundled at every `cargo build`.
function bundleOf(app) {
  if (process.platform === "darwin") return { targets: ["app"], macOS: { frameworks: [library("libknowledge_library.dylib")] } };
  const other = appOf(Object.keys(APPS).find((name) => name !== app.name));
  const defines = {
    OWN_PRODUCT: app.title, OWN_UNINSTALLER: app.uninstaller, OTHER_PRODUCT: other.title,
    SHARED_FOLDER, SHARED_DATA, LIBRARY_SOURCE: library("knowledge_library.dll"),
  };
  const hooks = library(`${app.name}.nsh`);
  const lines = Object.entries(defines).map(([name, value]) => `!define ${name} "${value}"`);
  writeFileSync(hooks, [...lines, `!include "${join(ROOT, "scripts", "installer", "hooks.nsh")}"`, ""].join("\r\n"));
  return { windows: { nsis: { installerHooks: hooks } } };
}

for (const name of names) {
  const app = appOf(name);
  const config = library(`${name}.conf.json`);
  writeFileSync(config, JSON.stringify({ bundle: bundleOf(app) }, null, 2));
  node(app.dir, join(ROOT, "node_modules", "@tauri-apps", "cli", "tauri.js"), "build", "--config", config, ...more);
}

if (process.platform === "darwin" && names.length > 1 && !args.includes("--no-bundle")) {
  const bundle = join(ROOT, "target", target ?? "", "release", "bundle");
  const folder = mkdtempSync(join(tmpdir(), "dmg-"));
  for (const name of names) {
    // As they are, signatures and links too.
    execFileSync("ditto", [join(bundle, "macos", `${APPS[name].title}.app`), join(folder, `${APPS[name].title}.app`)]);
  }
  symlinkSync("/Applications", join(folder, "Applications"));
  mkdirSync(join(bundle, "dmg"), { recursive: true });
  const image = join(bundle, "dmg", `${SHARED_FOLDER}_${versionOf(names[0])}.dmg`);
  execFileSync("hdiutil", ["create", "-volname", SHARED_FOLDER, "-srcfolder", folder, "-ov", "-format", "UDZO", image], { stdio: "inherit" });
  rmSync(folder, { recursive: true, force: true });
  console.log(`both apps: ${image}`);
}
