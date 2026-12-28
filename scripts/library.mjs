// Build the debug knowledge library, the DLL (macOS: dylib) both apps load, beside the apps' debug
// programs. The release one is built with the apps (scripts/installer.mjs).

import { execFileSync } from "node:child_process";
import { ROOT, withCargo } from "./apps.mjs";

execFileSync("cargo", ["build", "--package", "knowledge-library", "--lib"], { cwd: ROOT, env: withCargo(), stdio: "inherit" });
