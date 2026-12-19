import { execSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const isRelease = process.argv.includes("--release");
const profile = isRelease ? "release" : "debug";
const buildCmd = isRelease
  ? "cargo build -p relay-cli --release"
  : "cargo build -p relay-cli";

console.log(`[prepare-sidecar] Running: ${buildCmd}`);
execSync(buildCmd, { stdio: "inherit" });

const rustcInfo = execSync("rustc -vV", { encoding: "utf8" });
const hostMatch = rustcInfo.match(/^host:\s*(\S+)$/m);
if (!hostMatch) {
  throw new Error("Could not determine rustc host target triple");
}
const triple = hostMatch[1];
const ext = process.platform === "win32" ? ".exe" : "";

const src = path.resolve("target", profile, `relay-cli${ext}`);
if (!fs.existsSync(src)) {
  throw new Error(`Expected built binary not found at ${src}`);
}

const binDir = path.resolve("src-tauri", "binaries");
fs.mkdirSync(binDir, { recursive: true });
const dest = path.join(binDir, `relay-cli-${triple}${ext}`);
fs.copyFileSync(src, dest);
console.log(`[prepare-sidecar] Copied ${src} -> ${dest}`);
