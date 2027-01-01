// What the scripts have in common.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

export const root = path.resolve(import.meta.dirname, "..");
export const dist = path.join(root, "dist");
export const INSTALLER = "Gersang-Multi-Client-setup.exe";
export const TAURI = "node_modules/@tauri-apps/cli/tauri.js";

export const run = (program, args, env = {}) => execFileSync(program, args, { cwd: root, stdio: "inherit", env: { ...process.env, ...env } });
export const read = (program, ...args) => execFileSync(program, args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 26 }).trim();
export const stop = (why) => {
  console.error(why);
  process.exit(1);
};

const about = JSON.parse(read("cargo", "metadata", "--no-deps", "--format-version", "1"));
export const built = path.join(about.target_directory, "release");
export const { version } = about.packages.find((one) => one.name === "gersang-multi-client");
if (version !== JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8")).version) stop("Cargo.toml과 package.json의 버전이 다름");
