// Publishes the version in `Cargo.toml`:
//
//   yarn release           puts it up as a release
//   yarn release --check   does everything but that
//
// What goes up is the installer GitHub built of the newest commit of `main`, and tried out. It is
// signed here and not there: the key of the app is on the PC of whoever publishes it and nowhere
// else, so that nobody who gets at the account on GitHub gets at the PCs the app is on. It was
// made with
//
//   yarn tauri signer generate -w %USERPROFILE%\.tauri\gersang-multi-client.key
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { INSTALLER, TAURI, dist, read, root, run, stop, version } from "./project.mjs";

const HOME = "https://github.com/Kimhasa/gersang-multi-client";
const NAME = `Gersang Multi Client ${version}`;
const tag = `v${version}`;
const key = process.env.TAURI_SIGNING_PRIVATE_KEY_PATH ?? path.join(os.homedir(), ".tauri", "gersang-multi-client.key");

if (!fs.existsSync(key)) stop(`서명 키가 없음: ${key}`);
if (read("git", "status", "--porcelain")) stop("커밋하지 않은 변경이 있음");
run("git", ["fetch", "--quiet", "--tags", "origin", "main"]);
const commit = read("git", "rev-parse", "HEAD");
if (commit !== read("git", "rev-parse", "origin/main")) stop("main의 최신 커밋이 아님");
const tags = read("git", "tag", "--list", "v*", "--sort=-version:refname").split("\n").filter(Boolean);
if (tags.includes(tag)) stop(`${version}은 이미 릴리즈됨. 버전을 올려야 함`);

const ask = () => JSON.parse(read("gh", "run", "list", "--workflow", "ci.yml", "--branch", "main", "--commit", commit, "--limit", "1", "--json", "databaseId,status,conclusion"))[0];
let checks = ask();
if (!checks) stop("이 커밋의 CI 기록이 없음");
if (checks.status !== "completed") {
  run("gh", ["run", "watch", String(checks.databaseId), "--compact"]);
  checks = ask();
}
if (checks.conclusion !== "success") stop(`CI를 통과하지 못한 커밋: ${HOME}/actions/runs/${checks.databaseId}`);

const installer = path.join(dist, INSTALLER);
fs.rmSync(installer, { force: true });
run("gh", ["run", "download", String(checks.databaseId), "--name", "installer", "--dir", dist]);
const password = process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ?? "";
read(process.execPath, TAURI, "signer", "sign", "--private-key-path", key, "--password", password, "--app-version", version, installer);
const signature = fs.readFileSync(`${installer}.sig`, "utf8");
fs.rmSync(`${installer}.sig`);
if (!isOfTheApp(signature)) stop("앱이 아는 키로 서명되지 않음");

const platforms = { "windows-x86_64": { signature, url: `${HOME}/releases/download/${tag}/${INSTALLER}` } };
fs.writeFileSync(path.join(dist, "latest.json"), JSON.stringify({ version, pub_date: new Date().toISOString(), platforms }, null, 2) + "\n");
const notes = about();
fs.writeFileSync(path.join(dist, "notes.md"), notes);
console.log(`\n${notes}`);

if (process.argv.includes("--check")) {
  console.log(`확인만 함: ${NAME}, 커밋 ${commit.slice(0, 7)}`);
} else {
  const files = [INSTALLER, "latest.json"].map((name) => path.join(dist, name));
  run("gh", ["release", "create", tag, ...files, "--target", commit, "--title", NAME, "--notes-file", path.join(dist, "notes.md")]);
  const page = await fetch(`${HOME}/releases/latest/download/latest.json`).then((answer) => answer.json());
  if (page.version !== version) stop(`앱에는 아직 ${page.version}이 최신으로 보임`);
  console.log(`릴리즈함: ${HOME}/releases/tag/${tag}`);
}

/** Whether the app will take the installer: with another key than the one it knows, nobody would get this version. */
function isOfTheApp(signature) {
  const bytes = (text) => Buffer.from(text, "base64");
  const own = bytes(fs.readFileSync(path.join(root, "src-tauri/src/update.rs"), "utf8").match(/^const KEY: &str = "(.+)";$/m)[1]);
  const signed = bytes(bytes(signature).toString().split("\n")[1]);
  const known = crypto.createPublicKey({ key: Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), own.subarray(10)]), format: "der", type: "spki" });
  const sum = crypto.createHash("blake2b512").update(fs.readFileSync(installer)).digest();
  return crypto.verify(null, sum, known, signed.subarray(10));
}

/** What the page of the release says. What is new is taken from the commits since the last one. */
function about() {
  const since = tags.length ? read("git", "log", "--reverse", "--format=%s", `${tags[0]}..HEAD`).split("\n") : [];
  const news = since.flatMap((line) => line.match(/^(?:feat|fix|perf)(?:\(.+\))?: (.+)$/)?.slice(1) ?? []);
  return [
    `${NAME}입니다.`,
    "## 다운로드",
    `- **${INSTALLER}**: 설치 파일\n- **지원 환경**: Windows 10(64비트) 이상`,
    ...(news.length ? ["## 변경 사항", news.map((one) => `- ${one}`).join("\n")] : []),
    "## 버그 제보",
    `[Issues](${HOME}/issues)에 오류가 표시된 화면과 함께 남겨 주세요.`,
    "에이케이 인터렉티브의 제작이나 승인을 거치지 않은 비공식 프로그램입니다. 사용에 따른 책임은 사용자에게 있습니다.\n",
  ].join("\n\n");
}
