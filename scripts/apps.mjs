// The apps of this repository, for the other scripts. They have one version and one release; the
// paths under releases/ are read by the installed apps (crates/desktop, update.rs) and by the
// install scripts: they cannot move.

import { existsSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");

export const APPS = {
  "tachyon-to-api": {
    title: "Tachyon to API",
    manifest: "latest", // releases/<manifest>-github.json, -bitbucket.json: what its updates read
    uninstaller: "uninstall.exe",
  },
  "knowledge-mcp": {
    title: "Knowledge MCP",
    manifest: "latest-knowledge-mcp",
    uninstaller: "uninstall-knowledge-mcp.exe",
  },
};

/// The folder both are installed into on Windows, and the one of their settings and data.
export const SHARED_FOLDER = "Tachyon to API";
export const SHARED_DATA = "io.github.fyellow123.tachyon-to-api";

export function fail(message) {
  console.error(message);
  process.exit(1);
}

/// The app `name`, with its name and folder.
export function appOf(name) {
  const app = APPS[name];
  if (!app) fail(`which app? ${Object.keys(APPS).join(" or ")}`);
  return { name, dir: `apps/${name}`, ...app };
}

export function versionOf(name) {
  return JSON.parse(readFileSync(join(ROOT, "apps", name, "src-tauri", "tauri.conf.json"), "utf8")).version;
}

/// The environment with cargo on PATH: a new terminal, or an IDE's npm, may not have it there.
export function withCargo(env = process.env) {
  const bin = join(homedir(), ".cargo", "bin");
  const key = Object.keys(env).find((name) => name.toUpperCase() === "PATH") ?? "PATH";
  const path = env[key] ?? "";
  return existsSync(bin) && !path.split(delimiter).includes(bin) ? { ...env, [key]: `${bin}${delimiter}${path}` } : env;
}
