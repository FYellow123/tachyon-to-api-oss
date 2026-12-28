// Build the installers, with the knowledge library in them:
//
//   npm run installer                           both apps
//   npm run installer -- knowledge-mcp      one of them (or tachyon-to-api)
//   npm run installer -- [app] --signed --target universal-apple-darwin
//
// --signed: a release, with what the updater needs (each app's tauri.release.conf.json; wants the
// signing key). The rest goes to `tauri bundle`. They end up in target/[<target>/]release/bundle/. Windows: an
// installer each, into one folder (scripts/installer/hooks.nsh). macOS: one disk image with both
// apps (only when both are built).
//
// One `cargo build` makes the library and the apps, then `tauri bundle` packs each app. `tauri build`
// for each app, and the library before them, were three builds: each wants other features of the
// dependencies, so cargo compiled most of them again every time (592 crates instead of about 330).

import { execFileSync, spawn } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { appOf, APPS, fail, ROOT, SHARED_DATA, SHARED_FOLDER, versionOf, withCargo } from "./apps.mjs";

const args = process.argv.slice(2);
// `tauri build` starts with this (beforeBuildCommand): it would make an installer without the library,
// and an app that cannot search.
if (args[0] === "--check") fail("build installers with: npm run installer");
const names = args[0] && !args[0].startsWith("--") ? [appOf(args.shift()).name] : Object.keys(APPS);
const env = withCargo();
const target = args.includes("--target") ? args[args.indexOf("--target") + 1] : null;
const more = args.flatMap((arg) => (arg === "--signed" ? ["--config", "src-tauri/tauri.release.conf.json"] : [arg]));
const out = resolve(ROOT, process.env.CARGO_TARGET_DIR ?? "target");

const library = (file) => join(out, "library", file); // what the bundles take besides the programs
mkdirSync(library(""), { recursive: true });

/// The windows' files, of all apps at once: cargo builds them into the programs.
await Promise.all(names.map((name) => new Promise((done) => {
  const build = spawn("npm run build", { cwd: join(ROOT, "apps", name), env, stdio: "inherit", shell: true });
  build.on("close", (code) => (code === 0 ? done() : fail(`the window of ${name} could not be built`)));
})));

{
  const mac = process.platform === "darwin";
  const triples = target === "universal-apple-darwin" ? ["aarch64-apple-darwin", "x86_64-apple-darwin"] : target ? [target] : [];
  if (mac) {
    // As `tauri build` sets it: the oldest macOS the programs run on.
    const { bundle } = JSON.parse(readFileSync(join(ROOT, "apps", names[0], "src-tauri", "tauri.conf.json"), "utf8"));
    env.MACOSX_DEPLOYMENT_TARGET ??= bundle?.macOS?.minimumSystemVersion ?? "10.13";
  }
  execFileSync("cargo", [
    "build", "--release", ...["knowledge-library", ...names].flatMap((name) => ["--package", name]),
    "--features", "tauri/custom-protocol", ...triples.flatMap((triple) => ["--target", triple]),
  ], { cwd: ROOT, env, stdio: "inherit" });

  const file = mac ? "libknowledge_library.dylib" : "knowledge_library.dll";
  const built = (name) => (triples.length ? triples : [""]).map((triple) => join(out, triple, "release", name));
  if (triples.length > 1) {
    const universal = join(out, target, "release");
    mkdirSync(universal, { recursive: true });
    const fat = (name, to) => execFileSync("lipo", ["-create", ...built(name), "-output", to], { stdio: "inherit" });
    fat(file, library(file));
    for (const name of names) fat(name, join(universal, name)); // where `tauri bundle` looks
  } else copyFileSync(built(file)[0], library(file));
}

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
  const tauri = join(ROOT, "node_modules", "@tauri-apps", "cli", "tauri.js");
  execFileSync(process.execPath, [tauri, "bundle", "--config", config, ...more], { cwd: join(ROOT, app.dir), env, stdio: "inherit" });
}

if (process.platform === "darwin" && names.length > 1) {
  const bundle = join(out, target ?? "", "release", "bundle");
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
