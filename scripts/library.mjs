// Build the knowledge library, the DLL (macOS: dylib) both apps load:
//
//   node scripts/library.mjs                    debug, beside the apps' debug programs
//   node scripts/library.mjs --release          release, for the installers
//   node scripts/library.mjs --release --target universal-apple-darwin
//
// The release build is also copied to target/library/, where the installers take it from
// (scripts/installer.mjs).

import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { ROOT, withCargo } from "./apps.mjs";

const args = process.argv.slice(2);
const release = args.includes("--release");
const target = args.includes("--target") ? args[args.indexOf("--target") + 1] : null;
const env = withCargo();
const run = (command, argv) => execFileSync(command, argv, { cwd: ROOT, env, stdio: "inherit" });

/// What each system calls a library.
const FILE = { win32: "knowledge_library.dll", darwin: "libknowledge_library.dylib" }[process.platform] ?? "libknowledge_library.so";
const out = resolve(ROOT, process.env.CARGO_TARGET_DIR ?? "target");

function build(triple) {
  run("cargo", ["build", "--package", "knowledge-library", "--lib", ...(release ? ["--release"] : []), ...(triple ? ["--target", triple] : [])]);
  return join(out, triple ?? "", release ? "release" : "debug", FILE);
}

const universal = target === "universal-apple-darwin";
const built = universal ? ["aarch64-apple-darwin", "x86_64-apple-darwin"].map(build) : [build(target)];
if (release) {
  const folder = join(ROOT, "target", "library");
  mkdirSync(folder, { recursive: true });
  const to = join(folder, FILE);
  if (universal) run("lipo", ["-create", ...built, "-output", to]);
  else copyFileSync(built[0], to);
  console.log(`the library for the installers: ${to}`);
}
