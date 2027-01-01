// Builds the installer into `dist`. GitHub does so for every commit of `main`, and what is
// released is one of those; see `release.mjs`.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { INSTALLER, TAURI, built, dist, root, run, stop, version } from "./project.mjs";

// The compiler writes down where the sources were. The name of an account of this PC is nothing
// to publish.
const home = os.homedir();
run(process.execPath, [TAURI, "build"], { CARGO_ENCODED_RUSTFLAGS: `--remap-path-prefix=${home}=~` });
const program = fs.readFileSync(path.join(built, "gersang-multi-client.exe"));
for (const text of [home, os.userInfo().username]) {
  if (program.includes(Buffer.from(text)) || program.includes(Buffer.from(text, "utf16le"))) stop("프로그램에 이 PC의 계정 이름이 들어 있음");
}

const installer = path.join(dist, INSTALLER);
fs.mkdirSync(dist, { recursive: true });
fs.copyFileSync(path.join(built, "bundle", "nsis", `Gersang Multi Client_${version}_x64-setup.exe`), installer);
console.log(`${path.relative(root, installer)}: ${version}, ${(fs.statSync(installer).size / 1e6).toFixed(1)} MB`);
