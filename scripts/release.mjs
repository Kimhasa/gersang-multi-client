// Builds what is put up as a release, in `dist`: the installer, and the page the app reads to
// learn of it. The installer is signed with the key of the app, which is on the PC of whoever
// publishes it and nowhere else:
//
//   yarn tauri signer generate -w %USERPROFILE%\.tauri\gersang-multi-client.key
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const HOME = "https://github.com/Kimhasa/gersang-multi-client";
const NAME = "Gersang-Multi-Client-setup.exe";
const root = path.resolve(import.meta.dirname, "..");
const key = process.env.TAURI_SIGNING_PRIVATE_KEY_PATH ?? path.join(os.homedir(), ".tauri", "gersang-multi-client.key");
const run = (program, args, how = {}) => execFileSync(program, args, { cwd: root, stdio: "inherit", ...how });
const tauri = (...args) => run(process.execPath, ["node_modules/@tauri-apps/cli/tauri.js", ...args]);
const stop = (why) => {
  console.error(why);
  process.exit(1);
};

const about = JSON.parse(run("cargo", ["metadata", "--no-deps", "--format-version", "1"], { stdio: ["ignore", "pipe", "inherit"], maxBuffer: 1 << 26 }));
const { version } = about.packages.find((one) => one.name === "gersang-multi-client");
if (version !== JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8")).version) stop("Cargo.toml and package.json name different versions");
if (!fs.existsSync(key)) stop(`no key to sign with: ${key}`);

tauri("build");
const built = path.join(about.target_directory, "release");

// The compiler writes down where the sources were. The name of an account of this PC is nothing
// to publish; see `.cargo/config.toml`.
const program = fs.readFileSync(path.join(built, "gersang-multi-client.exe"));
const account = os.userInfo().username;
for (const text of [account, os.homedir()]) {
  if (program.includes(Buffer.from(text)) || program.includes(Buffer.from(text, "utf16le"))) stop("the name of this PC's account is in the program");
}

const dist = path.join(root, "dist"), installer = path.join(dist, NAME);
fs.mkdirSync(dist, { recursive: true });
const made = path.join(built, "bundle", "nsis", `Gersang Multi Client_${version}_x64-setup.exe`);
fs.copyFileSync(made, installer);
tauri("signer", "sign", "--private-key-path", key, "--password", process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ?? "", "--app-version", version, installer);
const signature = fs.readFileSync(`${installer}.sig`, "utf8");
fs.rmSync(`${installer}.sig`);
const platforms = { "windows-x86_64": { signature, url: `${HOME}/releases/download/v${version}/${NAME}` } };
fs.writeFileSync(path.join(dist, "latest.json"), JSON.stringify({ version, pub_date: new Date().toISOString(), platforms }, null, 2) + "\n");
console.log(`\ngh release create v${version} dist/${NAME} dist/latest.json`);
