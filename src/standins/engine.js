// Browser-only simulator. No disk, credentials or network access.
const clients = ["본클", "2클", "3클"];
const state = (text, icon, tone = "muted") => ({ text, icon, tone });
const faults = new Set();
function setFault(kind, on) {
  if (on) faults.add(kind);
  else faults.delete(kind);
}
function takeFault(kind) {
  return faults.delete(kind);
}
let links,
  theme,
  linkId,
  updateAvailable,
  update = null,
  cafe,
  choosing;
function leaveCreate() {
  const t = game.create;
  if (t) game.slots[t.i].folderFailure = null;
  if (t?.running || t?.deleting) t.background = true;
  else game.create = null;
}
const now = () => new Date().toTimeString().slice(0, 5);
const pathAt = (drive = "D") => drive + ":\\Gersang";
let game, accounts, page, options, menu, adding, hidden, launch, nextId, removing;
const account = (id) => accounts.find((a) => a.id === id);
const total = () => game.slots.filter((c) => c.live).length;
const assigned = (id) => id && game.slots.find((c) => c.id === id);
const blocked = (s, c, id) => s.slots.find((other) => other !== c && other.id === id);
const busyClient = (c) => !!(c.live || c.opening || c.auth || launch?.queue.includes(c));
const saved = (a) => !!(a?.user && a.saved && (!cafe || a.temporary));
const canRun = (s, c) =>
  !!c.path &&
  !workingOn(s, c) &&
  !busyClient(c) &&
  !runLock(s, c) &&
  (account(c.id)?.ok || saved(account(c.id))) &&
  !blocked(s, c, c.id);
const isBusy = (s) => !!taskReason(s) || s.slots.some(busyClient) || patchBusy(s) || folderWork(s);
function folder(s, drive) {
  s.slots[0].remembered = "";
  const path = pathAt(drive);
  s.slots.forEach((c, i) => {
    if (!i || c.path === s.path + (i + 1)) c.path = path + (i ? i + 1 : "");
  });
  if (path !== s.path) {
    resetTransfer(s);
    s.recovery = null;
    for (const c of s.slots) {
      c.update = null;
      c.problem = "";
      c.skipped = c.renewed = c.cleaned = false;
      c.damage = null;
    }
    s.slots[0].version = latest;
    assess(s);
  }
  s.path = path;
  s.checked = now();
  s.create = null;
}
let sets, currentSet, setConfirm, nextSet;
function clearAccounts() {
  sets = [{ id: 1, name: "1", slots: [null, null, null] }];
  currentSet = sets[0];
  nextSet = 2;
  setConfirm = false;
  accounts = [];
  launch = menu = adding = removing = null;
  game.slots.forEach((c) => {
    c.id = null;
    c.live = false;
    c.opening = 0;
    c.failed = false;
    c.auth = null;
  });
}
function forgetLogins() {
  launch = null;
  for (const a of accounts) Object.assign(a, { saved: false, ok: false, auth: null, wrong: false, until: 0 });
  for (const c of game.slots)
    Object.assign(c, { auth: null, opening: 0, wrong: false, until: 0, failNext: false });
}
function reset(hash = "") {
  transfer = codeClipboard = imported = null;
  choosing = hash === "first-pc";
  update = null;
  theme ??= new URLSearchParams(location.search).get("color") || "light";
  cafe = hash.startsWith("pc-");
  options = {
    tray: true,
    notify: true,
    start: false,
    lock: false,
    targets: [true, true, true],
    move: false,
    keys: ["F11", "Alt", "Ctrl + 1", "Ctrl + 2", "Ctrl + 3", ""],
  };
  links = ["거상 홈페이지", "출석 체크", "이벤트", "공지사항"]
    .slice(
      0,
      ["ready-no-links", "settings-links-empty"].includes(hash) ? 0 : hash === "settings-links-full" ? 4 : 3,
    )
    .map((name, i) => ({
      id: i + 1,
      name,
      url: "https://www.gersang.co.kr/" + ["", "attendance", "event", "notice"][i],
    }));
  linkId = 5;
  updateAvailable = hash === "app-update";
  launch = menu = adding = hidden = removing = null;
  for (const fault of ["create", "run", "delete", "adopt", "download", "apply", "recover", "damage"])
    setFault(fault, false);
  accounts = ["본캐", "부캐1", "창고"].map((name, i) => ({
    id: i + 1,
    name,
    ok: false,
    user: ["main01", "sub01", ""][i],
    saved: !cafe && i < 2,
    otp: i === 0,
  }));
  nextId = 4;
  const missing = hash.startsWith("first-run") || hash.startsWith("install");
  const patch = hash.startsWith("patch");
  const checking = hash.startsWith("create-") || hash.startsWith("folder-");
  const many = ["ready-sets", "set-rename", "set-delete", "set-delete-long", "ready-long"].includes(hash),
    queued = hash === "run-all-otp";
  const count = missing
    ? 0
    : checking
      ? [
          "create-inside-other",
          "create-taken",
          "create-change",
          "create-failed",
          "create-failed-space",
        ].includes(hash)
        ? 2
        : 1
      : patch ||
          hash.startsWith("file-") ||
          hash === "starting" ||
          hash.endsWith("paths-long") ||
          hash === "ready-missing-main" ||
          many ||
          queued ||
          hash === "extras-long"
        ? 3
        : 2;
  game = {
    path: missing ? "" : pathAt(),
    checked: "12:31",
    patch: patch ? "new" : "ready",
    partial: new Map(),
    folders: new Map(),
    pct: 0,
    create: null,
    refresh: 0,
    versionFailed: hash === "version-failed",
    scan: null,
    slots: clients.map((name, i) => ({
      name,
      i,
      version: 34803,
      id: i < count ? i + 1 : null,
      live: false,
      opening: 0,
      failed: false,
      auth: null,
      path: i < count ? pathAt() + (i ? i + 1 : "") : "",
    })),
  };
  page =
    hash.startsWith("extras") || hash.startsWith("settings-key")
      ? 2
      : hash.startsWith("settings") || updateAvailable
        ? 3
        : hash.startsWith("account")
          ? 1
          : 0;
  if (hash === "pc-accounts" || hash === "pc-account-add" || hash === "settings-wiped") page = 1;
  if (hash === "pc-settings" || hash === "pc-import-check-outside") page = 3;
  if (hash === "pc-extras") page = 2;
  if (hash === "pc-ready-in") accounts[0].ok = accounts[1].ok = true;
  if (hash === "settings-wiped") forgetLogins();
  if (many) {
    accounts.push({ id: 4, name: "부캐2", ok: true }, { id: 5, name: "부캐3", ok: true });
    nextId = 6;
  }
  sets = [{ id: 1, name: "1", slots: game.slots.map((c) => c.id) }];
  if (many) sets.push({ id: 2, name: "2", slots: [1, 4, 5] });
  currentSet = sets[0];
  nextSet = sets.length + 1;
  game.events = hash.startsWith("events");
  game.emptyEvents = hash === "events-empty";
  if (hash.startsWith("install"))
    game.install = {
      path: pathAt(),
      mode: hash === "installing" ? "ing" : hash.slice(8),
      files: hash === "install-check" ? 0 : hash === "install-failed" ? 21234 : 21657,
      begin: hash === "installing" ? Date.now() + 800 : 0,
    };
  if (hash === "extras-long") options.keys = options.keys.map((_, i) => "Ctrl + Alt + Shift + F" + (12 - i));
  if (queued) Object.assign(accounts[2], { name: "부캐2", user: "sub02", saved: true, otp: true });
  if (hash === "extras" || hash.startsWith("extras-key")) {
    game.slots[0].live = game.slots[1].live = true;
    savePositions();
  }
  if (hash === "account-otp") accounts[0].auth = "otp";
  if (hash === "otp" || hash === "otp-error" || queued) {
    game.slots[0].auth = "otp";
    game.slots[0].wrong = hash === "otp-error";
    if (queued) launch = { active: game.slots[0], queue: game.slots.slice(1) };
  }
  if (hash === "logging-in") Object.assign(game.slots[0], { auth: "pending", until: Date.now() + 1600 });
  if (hash === "set-delete-long") {
    sets.push({ id: 3 }, { id: 4 });
    sets.forEach((t, i) =>
      Object.assign(t, { name: "가나다라마바사아자차카타파하가나다" + i, slots: [1, 2, 3] }),
    );
    nextSet = 5;
  }
  if (missing || hash === "no-accounts") clearAccounts();
  if (hash === "running") game.slots[0].live = game.slots[1].live = true;
  if (hash === "opening") {
    accounts[0].ok = true;
    startClient(game.slots[0]);
  }
  game.slots.forEach((c) => {
    if (c.live) account(c.id).ok = true;
  });
  if (hash === "run-failed") game.slots[0].failed = true;

  if (hash === "accounts-empty") clearAccounts();
  if (hash === "accounts-seven" || hash === "accounts-17") {
    const extra = ["부캐2", "부캐3", "창고2", "창고3"];
    if (hash === "accounts-17") for (let n = 4; n < 14; n++) extra.push("부캐" + n);
    for (const name of extra) accounts.push({ id: nextId++, name, ok: false });
  }
  if (hash.endsWith("account-delete")) {
    page = 1;
    removing = 3;
  }
  if (hash === "file-check") game.scan = { pct: 42 };
  if (hash === "ready-long") {
    game.path = game.slots[0].path = "D:\\" + "거상폴더\\".repeat(15) + "게임";
    accounts[0].name = "가나다라마바사아자차카타파하가나다라";
    currentSet.name = accounts[0].name;
    game.long = true;
  }
  if (hash === "picker") menu = 0;
  if (patch || hash.startsWith("file-") || hash === "starting") previewTransfer(game, hash);
  if (checking) previewFolder(hash);
  if (hash === "folder-closing") {
    game.create.background = true;
    game.create.deleting = Date.now() + 900;
    game.closing = closeAfter(game);
    options.tray = false;
  }
  if (hash === "ready-missing") {
    game.slots[1].remembered = pathAt("E") + "2";
    game.slots[1].path = "";
  }
  if (hash === "ready-missing-main") {
    game.slots[0].remembered = game.path;
    game.slots[0].path = game.path = "";
  }
  if (hash.endsWith("paths-long")) {
    game.path = "D:\\" + "거상 설치 경로\\".repeat(9) + "Gersang";
    game.slots.forEach((c) => (c.path = game.path + (c.i ? c.i + 1 : "")));
  }
  if (hash.startsWith("failed-")) {
    const registered = ["failed-registered", "failed-change"].includes(hash);
    const c = game.slots[1];
    if (!registered) c.path = "";
    const t = openCreate(game, 1);
    if (hash === "failed-change") t.path = pathAt("E") + "2";
    t.background = true;
    t.adopting = hash === "failed-adopt";
    if (t.adopting) game.folders.set(folderKey(t.path), { kind: "valid", copy: false, version: latest });
    rememberFailure(t, hash === "failed-registered" || hash === "failed-delete");
  }
  if (hash === "settings-folder-invalid" || hash === "first-run-invalid")
    chooseGame(game, "E:\\Downloads", false);
  if (hash === "settings-folder-taken") chooseGame(game, game.slots[1].path, true);
  if (
    [
      "install-existing",
      "install-empty",
      "install-other",
      "install-low",
      "install-denied",
      "install-unreadable",
      "install-resume",
    ].includes(hash)
  ) {
    Object.assign(game.install, { mode: "check", kind: hash.slice(8), low: hash === "install-low" });
    if (hash === "install-resume") game.partial.set(folderKey(game.install.path), 21657);
    game.install.files = game.partial.get(folderKey(game.install.path)) || 0;
  }
  if (hash.startsWith("browser") && hash !== "browser-otp") accounts[0].ok = true;
  if (hash === "browser-many")
    for (const name of ["부캐2", "부캐3", "창고2", "창고3", "부캐4", "부캐5", "부캐6"])
      accounts.push({ id: nextId++, name, ok: true });
  if (hash === "browser-empty") clearAccounts();
  if (hash.startsWith("settings-export")) {
    sets.push({ id: nextSet++, name: "생산", slots: [3, 1, null] });
    options.keys[5] = "F10";
  }
  if (game.create) game.create.confirm = false;
  if (["settings-import-done", "accounts-imported", "pc-ready-imported"].includes(hash))
    applySettings(exampleSettings());
  if (cafe) options.tray = options.start = false;
  options.download = false;
}
const downloadEnd = 80,
  latest = 34803;
const fullCopy = (s, c) => !!c.i && !!s.folders.get(folderKey(c.path))?.copy;
const registered = (s) => s.slots.filter((c) => c.path);
const named = (list) => list.map((c) => c.name).join(", ");
const patchNames = (s, list) => (list.length === registered(s).length ? "게임" : named(list));
const damaged = (s) => registered(s).filter((c) => c.damage?.length);
const unfinished = (c) => c.update && c.update !== "done";
function targets(s) {
  const all = registered(s);
  if (s.repair) return damaged(s);
  const need = (c) => unfinished(c) || c.version < latest || c.renewed;
  return all
    .filter((c) => need(c) || (need(s.slots[0]) && !fullCopy(s, c) && c.update !== "done"))
    .sort((a, b) => Number(fullCopy(s, a)) - Number(fullCopy(s, b)) || a.i - b.i);
}
function assess(s) {
  if (patchBusy(s)) return;
  if (s.repair) {
    if (damaged(s).length && !registered(s).some((c) => c.version < latest || c.renewed)) return;
    resetTransfer(s);
    for (const c of s.slots) c.problem = "";
  }
  const list = targets(s);
  for (const c of list) c.update ||= "needed";
  if (!list.length) resetTransfer(s);
  else if (s.patch === "ready") s.patch = "new";
  else if (s.patch === "failed" && !s.downloadError && !list.some((c) => c.update === "failed"))
    s.patch = "new";
}
const transferSize = (s) =>
  s.mb || (s.repair ? 210 : targets(s).some((c) => !c.i || fullCopy(s, c)) ? 640 : 36);
function conflictName(s, list) {
  const usesMain = list.includes(s.slots[0]);
  const busy = registered(s).filter(
    (c) => busyClient(c) && (list.includes(c) || (usesMain && !fullCopy(s, c))),
  );
  return busy.length ? named(busy) + " 종료 필요" : "";
}
function preflight(s, c) {
  const busy = conflictName(s, [c]);
  if (busy) return busy;
  if (c.noWrite) return "쓰기 권한 없음";
  if (c.shortage) return "여유 공간 " + c.shortage + " GB 부족";
  if (c.inUse) return "다른 프로그램에서 파일 사용 중";
  if (c.errorCode) return "알 수 없는 오류 (" + Number(c.errorCode) + ")";
  return "";
}
const recoveryName = (s) => clients[s.recovery.i] + " 중단된 패치 정리";
const recovering = (s) => s.recovery?.mode === "active";
const sharedWith = (s, c, owner) => c === owner || (!owner.i && !fullCopy(s, c));
function runLock(s, c) {
  if (s.slots[0].remembered) return "게임 폴더 없음";
  if (c.folderBroken) return "클라 폴더 손상";
  if (s.starting) return "상태 확인 중";
  if (recovering(s)) return recoveryName(s) + " 중";
  if (s.recovery && sharedWith(s, c, s.slots[s.recovery.i])) return "중단된 패치 정리 필요";
  if (s.scan) return "게임 파일 검사 중";
  if (s.patch === "applying" || (s.patch === "verifying" && s.staged))
    return s.repair ? "파일 복구 중" : "게임 패치 중";
  if (s.repair && patchBusy(s) && damaged(s).some((a) => sharedWith(s, c, a))) return "파일 복구 중";
  if (c.update) return patchBusy(s) ? "게임 패치 중" : "게임 패치 필요";
  return "";
}
function taskReason(s) {
  if (s.install) return s.install.mode === "failed" ? "게임 설치 실패" : "게임 설치 중";
  if (folderWork(s)) return workName(s.create);
  if (s.starting) return "상태 확인 중";
  if (s.recovery) return recovering(s) ? recoveryName(s) + " 중" : "중단된 패치 정리 필요";
  if (s.scan) return "게임 파일 검사 중";
  if (patchBusy(s)) return s.repair ? "파일 복구 중" : "게임 패치 중";
  return "";
}
function scanBlock(s) {
  return (
    taskReason(s) ||
    (!s.path
      ? "게임 폴더 선택 필요"
      : targets(s).length && !s.repair
        ? "게임 패치 필요"
        : s.slots.some(busyClient)
          ? "클라 사용 중"
          : "")
  );
}
const warningOnly = (t) => t?.failed && !t.adopting && creationCheck(t).problems > 0;
const hasProblem = (s) =>
  s.install?.mode === "failed" ||
  (s.create?.failed && !warningOnly(s.create)) ||
  s.create?.deleteFailed ||
  s.patch === "failed" ||
  s.slots.some(
    (c) => c.problem || c.failed || c.folderBroken || (c.folderFailure && !warningOnly(c.folderFailure)),
  ) ||
  s.recovery?.mode === "failed" ||
  damaged(s).length;
const needsMark = (s) =>
  hasProblem(s) ||
  s.recovery ||
  !s.path ||
  s.patch !== "ready" ||
  s.slots.some((c) => c.remembered || c.folderFailure) ||
  (s.create && !folderWork(s) && creationCheck(s.create).problems);
function rememberFailure(t, deletion) {
  const c = game.slots[t.i];
  t.running = false;
  t.deleting = 0;
  t.failed = !deletion;
  t.deleteFailed = deletion;
  if (deletion) {
    const key = folderKey(t.path);
    game.folders.set(key, { ...game.folders.get(key), kind: "broken" });
    if (c.path && folderKey(c.path) === key) c.folderBroken = true;
  }
  if (t.background) {
    t.background = false;
    c.folderFailure = t;
    game.create = null;
  }
}
function notice(s, label, note = "", hold = false) {
  s.result = { label, note };
  s.checkedUntil = hold ? Infinity : Date.now() + 1800;
}
function breakFiles(c, n = 12) {
  c.damage = Array.from(
    { length: n },
    (_, i) => "Data\\Map\\Map" + String(34 + c.i * 100 + i).padStart(3, "0") + ".pak",
  );
}
const damageLabel = (list) => "손상 파일 " + list.reduce((n, c) => n + c.damage.length, 0) + "개";
function fileList(list) {
  const files = list.flatMap((c) => c.damage);
  return files
    .slice(0, 10)
    .concat(files.length > 10 ? ["외 " + (files.length - 10) + "개"] : [])
    .join("\n");
}

function cardState(s, c) {
  const result = (text, symbol, tone = "", stripe = "", note = "", color = "bad", tip = "") => ({
    status: state(text, symbol, tone || "muted"),
    stripe,
    reason: note ? { text: note, tone: color, tip } : null,
  });
  const active = (text) => result(text, "loader", "", "opening");
  const warn = (text, note = "", color = "warn") =>
    result(text, "triangle-alert", "warn", "waiting", note, color);
  const fail = (text, note, tip) => result(text, "circle-x", "bad", "failed", note, "bad", tip);
  const rec = s.recovery?.i === c.i ? s.recovery.mode : "",
    f = c.folderFailure;
  if (s.starting) return active("상태 확인 중");
  if (rec === "active") return active("중단된 패치 정리 중");
  if (c.update === "applying") return active("패치 적용 중");
  if (c.repairing) return active("파일 복구 중");
  if (workingOn(s, c))
    return active(s.create.deleting ? "폴더 삭제 중" : s.create.adopting ? "폴더 검사 중" : "생성 중");
  if (!c.i && s.install)
    return s.install.mode === "failed"
      ? fail("게임 설치 실패")
      : s.install.mode === "paused"
        ? result("게임 설치 일시 정지", "pause")
        : active("게임 설치 중");
  if (c.remembered) return warn(c.i ? "클라 폴더 없음" : "게임 폴더 없음");
  if (!c.i && !s.path) return result("게임 폴더 미지정", "minus", "", "", s.rejected?.error);
  if (c.folderBroken) return fail("클라 폴더 손상", "폴더 삭제 실패");
  if (rec === "wait") return warn("중단된 패치 정리 대기 중", c.name + " 종료 필요");
  if (rec === "failed") return fail("중단된 패치 정리 실패", "다른 프로그램에서 파일 사용 중");
  if (c.update === "failed") return fail("패치 실패", c.problem);
  if (c.update === "needed") {
    const reason = c.skipped
      ? "본클 패치 후 진행"
      : c.cleaned
        ? "중단된 패치 정리 완료"
        : c.renewed
          ? "패치 파일 갱신"
          : c.i && c.version !== s.slots[0].version
            ? "게임 버전 " + c.version
            : "";
    return warn("패치 필요", reason, c.skipped || c.renewed ? "warn" : "muted");
  }
  if (c.update === "waiting") return result("패치 대기 중", "minus");
  if (c.update === "done") return result("패치 완료", "check", "good");
  if (c.auth === "otp") return warn("OTP 입력");
  if (c.auth === "pending") return active("로그인 중");
  if (launch?.queue.includes(c)) return result("실행 대기 중", "minus");
  if (c.opening) return active("실행 준비 중");
  if (c.live) return result("실행 중", "circle-play", "good", "live");
  if (c.failed) return fail("클라 실행 실패", "게임 실행기 응답 없음");
  if (c.damage?.length)
    return fail(c.problem ? "파일 복구 실패" : "파일 손상", c.problem || damageLabel([c]), fileList([c]));
  if (c.path) return result("준비 완료", "check", "ready", "", f ? "폴더 변경 실패" : "");
  if (f)
    return warningOnly(f)
      ? warn("검사 오류", creationCheck(f).note)
      : f.adopting && !f.deleteFailed
        ? fail("클라 폴더 검사 실패", "클라 폴더 읽기 실패")
        : fail(f.deleteFailed ? "폴더 삭제 실패" : "클라 생성 실패", "다른 프로그램에서 파일 사용 중");
  return result("생성 전", "minus");
}
function resetTransfer(s) {
  Object.assign(s, {
    patch: "ready",
    pct: 0,
    repair: false,
    staged: false,
    mb: 0,
    job: null,
    downloadError: "",
    checkedUntil: 0,
  });
}

function precheck(s, list, next) {
  for (const c of list) {
    c.cleaned = false;
    c.skipped = !s.repair && !!c.i && !fullCopy(s, c) && !!s.slots[0].problem;
    c.problem = c.skipped ? "" : preflight(s, c);
    if (!s.repair) c.update = c.problem ? "failed" : c.skipped ? "needed" : next;
  }
}
function syncPatch(s) {
  const order = targets(s);
  s.job = { order, base: Math.max(downloadEnd, s.pct), index: 0, done: 0, step: 0 };
  precheck(s, order, "waiting");
}
function applyNext(s) {
  const job = s.job;
  while (job.index < job.order.length) {
    const c = job.order[job.index];
    if (!s.repair && c.i && !fullCopy(s, c) && s.slots[0].update === "failed") {
      c.update = "needed";
      c.skipped = true;
      c.problem = "";
    } else {
      c.problem = preflight(s, c) || (takeFault("apply") ? "여유 공간 0.4 GB 부족" : "");
      if (!c.problem) {
        job.step = 0;
        job.active = c;
        if (s.repair) c.repairing = true;
        else c.update = "applying";
        return;
      }
      if (!s.repair) c.update = "failed";
    }
    job.index++;
  }
  finishBatch(s);
}
function finishBatch(s) {
  const { order } = s.job;
  for (const c of order) if (c.update === "done") c.update = null;
  if (order.some((c) => c.problem)) {
    s.patch = "failed";
    s.job = null;
    return;
  }
  const message = patchNames(s, order) + (s.repair ? " 파일 복구 완료" : " 패치 완료");
  resetTransfer(s);
  s.checked = now();
  notice(s, message);
}
function advanceApply(s) {
  const job = s.job,
    c = job.active;
  job.step++;
  const share = (100 - job.base) / job.order.length;
  s.pct = Math.max(s.pct, Math.floor(job.base + share * (job.done + job.step / 8) + 1e-6));
  if (job.step < 8) return false;
  if (s.repair) {
    c.damage = null;
    c.repairing = false;
  } else {
    c.update = "done";
    c.version = latest;
    c.renewed = false;
    if (c.damage && c.replaced) c.damage = c.damage.filter((file) => !c.replaced.includes(file));
    const entry = s.folders.get(folderKey(c.path));
    if (entry) entry.version = latest;
  }
  job.done++;
  job.index++;
  if (s.closing) {
    for (const a of job.order) {
      if (a.update) a.update = a.update === "done" ? null : "needed";
      a.problem = "";
      a.skipped = false;
    }
    s.job = null;
    if (targets(s).length) {
      s.patch = "new";
      s.staged = true;
      s.pct = downloadEnd;
    } else resetTransfer(s);
  } else applyNext(s);
  return true;
}
function beginApply(s) {
  s.staged = true;
  s.patch = "applying";
  s.pct = Math.max(downloadEnd, s.pct);
  syncPatch(s);
  applyNext(s);
}
function startTransfer(s) {
  if (s.patch === "patching" || (s.patch === "verifying" && !s.staged)) {
    s.patch = "paused";
    return;
  }
  if (s.patch === "applying" || s.patch === "verifying") return;
  if (s.patch === "ready" && damaged(s).length) s.repair = true;
  const list = targets(s);
  if (!list.length || conflictName(s, list)) return;
  s.checkedUntil = 0;
  s.mb = transferSize(s);
  if (!s.staged) {
    precheck(s, list, "needed");
    if (list.every((c) => c.problem || c.skipped)) {
      s.patch = "failed";
      s.downloadError = "";
      return;
    }
    s.fromVersion = Math.min(latest, Math.min(...list.map((c) => c.version)) + 1);
  }
  const verify = s.staged || s.pct > 0;
  s.downloadError = "";
  s.patch = verify ? "verifying" : "patching";
  if (verify) s.verifyUntil = Date.now() + 600;
  if (!s.repair && !s.staged) for (const c of list) if (!c.problem && !c.skipped) c.update = "waiting";
}
function beginRecovery(s, i, mode = "active") {
  s.recovery = { i, mode, until: Date.now() + 1600 };
}
function tickTransfer(s) {
  if (s.starting && Date.now() >= s.starting) {
    s.starting = 0;
    return true;
  }
  if (recovering(s) && Date.now() >= s.recovery.until) {
    const c = s.slots[s.recovery.i];
    if (takeFault("recover")) s.recovery.mode = "failed";
    else {
      s.recovery = null;
      if (c.version === latest) {
        c.update = null;
        if (c.mismatch) breakFiles(c);
        assess(s);
      } else {
        c.cleaned = true;
        c.update = "needed";
        s.staged = true;
        s.patch = "new";
        s.pct = downloadEnd;
      }
    }
    return true;
  }
  if (s.patch === "verifying" && Date.now() >= s.verifyUntil) {
    if (s.staged) beginApply(s);
    else s.patch = "patching";
    return true;
  }
  if (s.patch === "applying") return advanceApply(s);
  if (s.patch !== "patching") return false;
  s.pct = Math.min(downloadEnd, s.pct + 2);
  if (faults.has("download") && s.pct >= (s.repair ? 40 : 54)) {
    takeFault("download");
    s.downloadError = "서버 응답 없음";
    s.patch = "failed";
    for (const c of targets(s)) if (c.update) c.update = "needed";
    return true;
  }
  if (s.pct === downloadEnd) {
    beginApply(s);
    return true;
  }
  return false;
}
function closeAfter(s) {
  if (s.install?.deleting) return "설치 폴더 삭제 후 앱 종료";
  if (s.create?.deleting) return clients[s.create.i] + " 폴더 삭제 후 앱 종료";
  if (recovering(s)) return recoveryName(s) + " 후 앱 종료";
  if (s.patch === "applying")
    return s.job.active.name + (s.repair ? " 파일 복구" : " 패치 적용") + " 후 앱 종료";
  return "";
}
function finishClose(s) {
  s.closing = "";
  launch = null;
  for (const c of s.slots) {
    c.opening = 0;
    c.auth = null;
  }
  s.create = null;
  s.scan = null;
  if (s.patch === "patching" || s.patch === "verifying") s.patch = s.staged ? "new" : "paused";
  if (s.install?.mode === "ing") s.install.mode = "paused";
  if (s.patch === "failed" && s.downloadError) {
    s.patch = s.pct ? "paused" : s.repair ? "ready" : "new";
    s.downloadError = "";
    if (s.pct && !s.repair) for (const c of targets(s)) c.update = "waiting";
  }
  if (s.patch === "failed" && s.staged) {
    for (const c of targets(s)) {
      if (c.update) c.update = "needed";
      c.skipped = false;
      c.problem = "";
    }
    s.patch = "new";
    s.pct = downloadEnd;
  }
  if (cafe) {
    clearAccounts();
    choosing = true;
  }
  hidden = "closed";
}
function previewTransfer(s, hash) {
  const [main, second, third] = s.slots;
  for (const a of accounts) a.ok = true;
  if (hash === "starting") {
    s.starting = Date.now() + 800;
    return;
  }
  if (hash === "file-check") return;
  if (hash === "file-check-done") {
    notice(s, "게임 파일 이상 없음", "62,807개 확인", true);
    return;
  }
  if (hash === "patch-done") {
    s.patch = "ready";
    notice(s, "게임 패치 완료", "", true);
    return;
  }
  const files = hash.startsWith("file-");
  if (files) {
    breakFiles(second);
    if (hash === "file-damaged") return;
    s.repair = true;
    s.mb = 210;
  } else {
    if (hash === "patch-failed-main")
      s.folders.set(folderKey(third.path), { kind: "valid", copy: true, version: latest });
    if (hash === "patch-order")
      s.folders.set(folderKey(second.path), { kind: "valid", copy: true, version: 34801 });
    const partial =
      ["patch-partial", "patch-failed", "patch-staged", "patch-renewed"].includes(hash) ||
      hash.startsWith("patch-recover");
    for (const c of partial ? [third] : s.slots) {
      c.version = 34801;
      c.update = "needed";
    }
    if (hash === "patch-partial") main.live = true;
    if (hash === "patch-running") main.live = second.live = true;
    if (hash === "patch-renewed") {
      third.renewed = true;
      third.version = latest;
    }
    if (hash === "patch-staged") {
      s.staged = true;
      s.pct = 80;
    }
    if (hash.startsWith("patch-recover")) {
      third.live = hash.endsWith("wait");
      beginRecovery(s, 2, third.live ? "wait" : hash.endsWith("failed") ? "failed" : "active");
      return;
    }
  }
  if (hash === "patch-download-failed" || hash === "file-repair-download-failed") {
    Object.assign(s, { patch: "failed", pct: files ? 40 : 54, downloadError: "서버 응답 없음" });
    return;
  }
  if (["patch-failed", "patch-failed-middle", "patch-failed-main", "file-repair-failed"].includes(hash)) {
    const c = files || hash.endsWith("middle") ? second : hash.endsWith("main") ? main : third;
    if (!files)
      for (const a of s.slots) {
        if (a === c) a.update = "failed";
        else if (c === main && a === second) a.skipped = true;
        else {
          a.update = null;
          a.version = latest;
        }
      }
    c.problem = "여유 공간 0.4 GB 부족";
    Object.assign(s, { patch: "failed", pct: files ? 80 : c === main ? 86 : 93, staged: true });
    return;
  }
  if (["patch-applying", "patch-closing", "file-repair-applying"].includes(hash)) {
    s.pct = 80;
    beginApply(s);
    for (let i = 0; i < (files ? 4 : 8); i++) advanceApply(s);
    if (hash === "patch-closing") {
      options.tray = false;
      s.closing = closeAfter(s);
    }
  } else if (
    ["patching", "patch-paused", "patch-settings", "file-repairing", "file-repair-paused"].includes(hash)
  ) {
    startTransfer(s);
    s.pct = files ? 40 : 37;
    if (hash.endsWith("paused")) s.patch = "paused";
    if (hash === "patch-settings") page = 3;
  }
}
function scanNote(s) {
  const targets = s.slots.filter((c) => c.path);
  const slot = targets[Math.floor((s.scan.pct * targets.length) / 100)];
  return slot.name + " 게임 파일 검사 중";
}
function client(s, c) {
  const a = account(c.id),
    work = workingOn(s, c) ? s.create : null;
  const path =
    work?.path ||
    (!c.i && (s.install?.path || (!s.path && s.rejected?.path))) ||
    c.path ||
    c.remembered ||
    c.folderFailure?.path ||
    "";
  const pathName = !c.i && s.rejected && !s.path ? "선택한 폴더" : c.name + " 폴더";
  const otp = c.auth === "otp",
    pending = c.auth === "pending";
  let label = "실행",
    cmd = "run",
    off = !canRun(s, c) || !!launch;
  if (work) {
    label = work.deleting ? "폴더 삭제" : work.adopting ? "기존 폴더 사용" : "생성";
    cmd = "build";
    off = true;
  } else if (!c.i && s.install) {
    label = "설치 중단";
    cmd = "install-stop";
    off = false;
  } else if (c.remembered || c.folderBroken) {
    label = "폴더 변경";
    cmd = c.i ? "create" : "folder";
    off = c.i ? createBlocked(s, c) : !!s.install;
  } else if (c.opening || pending) {
    label = "취소";
    cmd = "cancel-run";
    off = false;
  } else if (c.live) {
    label = "창 전환";
    cmd = "show";
    off = false;
  } else if (!c.path) {
    label = c.i ? "생성" : "폴더 선택";
    cmd = c.i ? "create" : "folder";
    off = !!s.install || (!!c.i && createBlocked(s, c));
  } else if (!s.starting && !runLock(s, c) && !c.update && a && !a.ok && !saved(a)) {
    label = "로그인";
    cmd = "sign";
    off = false;
  } else if (c.failed) label = "다시 시도";
  const { status, stripe, reason } = cardState(s, c);
  return {
    name: c.name,
    made: !!c.path,
    live: !!c.live,
    account: c.id,
    login: saved(a) && !a.ok ? state("실행 시 자동 로그인", "log-in") : a ? loginWord(a) : null,
    otp,
    accountOff: s.starting
      ? "상태 확인 중"
      : s.install
        ? taskReason(s)
        : !s.path
          ? "게임 폴더 선택 필요"
          : busyClient(c)
            ? "클라 사용 중"
            : null,
    path,
    pathName,
    status,
    stripe,
    reason,
    action: { does: cmd === "build" ? "create" : cmd, label, off: off ? why(cmd, c.i) : null },
  };
}
function why(cmd, id) {
  if (game.starting) return "상태 확인 중";
  if (cmd === "all" && game.slots[0].remembered) return "게임 폴더 없음";
  if (game.scan && ["confirm-folder", "erase-folder", "build", "change", "method"].includes(cmd))
    return "게임 파일 검사 중";
  if (game.install?.deleting) return "폴더 삭제 중";
  if (["folder", "create", "set-folder", "check-files", "menu"].includes(cmd) && game.install)
    return taskReason(game);
  if (cmd === "check-files") return scanBlock(game);
  if (["create", "set-folder"].includes(cmd) && taskReason(game)) return taskReason(game);
  if (cmd === "run" && runLock(game, game.slots[+id])) return runLock(game, game.slots[+id]);
  if (cmd === "run" && launch) return "실행 대기 중";
  if (cmd === "build" || cmd === "method" || cmd === "change" || cmd === "confirm-folder") {
    const t = game.create;
    if (t.deleting) return t.background ? workName(t) : "폴더 삭제 중";
    if (t.running) return workName(t);
    if (cmd === "method") return "기존 클라 폴더의 생성 방식 유지";
    const result = creationCheck(t);
    return result.needsMain && !result.problems
      ? result.needsMain
      : t.deleteFailed && !t.confirm
        ? "클라 폴더 변경 또는 삭제 필요"
        : result.note;
  }
  if (cmd === "install")
    return game.install?.confirm ? "폴더 삭제 여부 선택 필요" : "게임 설치 폴더 변경 필요";
  if (cmd === "patch") {
    if (game.patch === "applying" || game.patch === "verifying")
      return game.repair ? "파일 복구 중 일시 정지 불가" : "패치 적용 중 일시 정지 불가";
    return conflictName(game, game.patch === "ready" ? damaged(game) : targets(game));
  }
  if (!game.path) return "게임 폴더 선택 필요";
  if (game.scan) return "게임 파일 검사 중";

  if (cmd === "run" && !game.slots[+id].id) return accounts.length ? "계정 선택 필요" : "계정 등록 필요";

  if (cmd === "all")
    return launch
      ? "클라 순차 실행 중"
      : game.slots.some((c) => c.opening)
        ? "클라 실행 준비 중"
        : total()
          ? "추가로 실행할 클라 없음"
          : "계정 선택 또는 로그인 필요";
  if (folderWork(game)) return workName(game.create);
  return "클라 사용 중";
}
function footer(title, note, cmd, label, opts = {}) {
  const { pct = 0, disabled = false, cls = "", size = null, tip = "", failed = false } = opts;
  let does =
    {
      all: "run-all",
      "install-check": "install-open",
      "install-toggle": "install-pause",
      build: "create",
    }[cmd] || cmd;
  if (cmd === "patch" && ["일시 정지", "다운로드 재개"].includes(label)) does = "patch-pause";
  return {
    title,
    note,
    look: title.endsWith("%") ? "rate" : cls ? "word" : "count",
    tone: cls.split(" ")[1] || "",
    percent: pct,
    tip,
    failed,
    size: typeof size === "string" ? { done: "", total: size } : size,
    action: { does, label, off: disabled ? (cmd === "recover" ? title : why(cmd)) : null },
  };
}
function operationFoot(s) {
  const targetsNow = targets(s),
    list = s.repair || s.patch !== "ready" ? targetsNow : damaged(s);
  const busy = conflictName(s, list),
    name = patchNames(s, list);
  const make = (value, note, label, cls = "", extra = {}) =>
    footer(value, note, "patch", label, { cls, ...extra });
  const pct = s.pct,
    totalMB = transferSize(s),
    amount = Math.round((totalMB * Math.min(pct, downloadEnd)) / downloadEnd);
  const size = { done: `${amount} MB`, total: `${totalMB} MB` };
  const subject = s.repair ? "복구 파일" : "패치";
  if (s.patch === "ready")
    return make(name + " 파일 손상", busy || damageLabel(list), "파일 복구", "word bad", {
      disabled: !!busy,
      tip: busy ? "" : fileList(list),
    });
  if (s.patch === "new")
    return make(
      name + (s.repair ? " 파일 손상" : " 패치 필요"),
      busy,
      s.repair ? "파일 복구" : s.staged ? "패치 적용" : "패치 다운로드",
      s.repair ? "word bad" : "word warn",
      { size: s.staged ? "" : totalMB + " MB", disabled: !!busy },
    );
  if (s.patch === "failed") {
    if (s.downloadError)
      return make(subject + " 다운로드 실패", busy || s.downloadError, "다시 시도", "word bad", {
        pct,
        size,
        disabled: !!busy,
        failed: true,
      });
    const errors = list.filter((c) => c.problem);
    const note = new Set(errors.map((c) => c.problem)).size === 1 ? errors[0].problem : "";
    return make(
      patchNames(s, errors) + (s.repair ? " 파일 복구 실패" : " 패치 실패"),
      busy || note,
      "다시 시도",
      "word bad",
      { pct, disabled: !!busy, failed: true },
    );
  }
  if (s.patch === "applying")
    return make(
      pct + "%",
      s.job.active.name + (s.repair ? " 파일 복구 중" : " 패치 적용 중"),
      "일시 정지",
      "",
      { pct, disabled: true },
    );
  const paused = s.patch === "paused",
    check = s.patch === "verifying";
  const note = check
    ? "다운로드한 파일 확인 중"
    : subject + (paused ? " 다운로드 일시 정지" : " 다운로드 중");
  return make(pct + "%", (paused && busy) || note, paused ? "다운로드 재개" : "일시 정지", "", {
    pct,
    size: s.staged ? "" : size,
    disabled: (paused && !!busy) || (check && s.staged),
  });
}
function clientFoot(s) {
  if (folderWork(s)) return workFooter(s.create);
  if (s.install) {
    const t = s.install,
      failed = t.mode === "failed",
      paused = t.mode === "paused",
      pct = Math.round((t.files * 100) / 62807);
    return footer(
      failed ? "게임 설치 실패" : pct + "%",
      failed ? "서버 응답 없음" : `게임 설치 파일 ${t.files.toLocaleString("en-US")} / 62,807개`,
      "install-toggle",
      failed ? "다시 시도" : paused ? "다운로드 재개" : "일시 정지",
      {
        pct,
        failed,
        cls: failed ? "word bad" : "",
        size: { done: `${((17.4 * t.files) / 62807).toFixed(1)} GB`, total: `17.4 GB` },
      },
    );
  }
  if (s.slots[0].remembered)
    return footer("게임 폴더 없음", "", "all", "클라 전체 실행", { cls: "word warn", disabled: true });
  if (!s.path) return footer("게임 폴더 없음", "", "install-check", "게임 설치", { cls: "word" });
  if (s.starting) return footer("상태 확인 중", "", "all", "클라 전체 실행", { cls: "word", disabled: true });
  if (s.recovery) {
    const r = s.recovery,
      fail = r.mode === "failed",
      wait = r.mode === "wait";
    return footer(
      recoveryName(s) + (fail ? " 실패" : wait ? " 대기 중" : " 중"),
      fail ? "다른 프로그램에서 파일 사용 중" : wait ? clients[r.i] + " 종료 필요" : "",
      "recover",
      fail ? "다시 시도" : "패치 적용",
      { cls: fail ? "word bad" : wait ? "word warn" : "word", disabled: !fail },
    );
  }
  if (launch)
    return footer(
      launch.active.auth === "otp" ? "OTP 입력 대기" : total() + "/3",
      launch.active.auth === "otp" ? launch.active.name : "클라 순차 실행 중",
      "stop-all",
      "취소",
      { cls: launch.active.auth === "otp" ? "word warn" : "" },
    );
  if (s.scan) return footer(s.scan.pct + "%", scanNote(s), "scan-cancel", "취소", { pct: s.scan.pct });
  if (s.patch !== "ready" || damaged(s).length) return operationFoot(s);
  const result = s.checkedUntil && s.result;
  const disabled = s.slots.some((c) => c.auth || c.opening) || !s.slots.some((c) => canRun(s, c));
  if (result)
    return footer(
      result.label,
      result.note,
      accounts.length ? "all" : "add-account",
      accounts.length ? "클라 전체 실행" : "계정 등록",
      { cls: "word good", pct: 100, disabled: !!accounts.length && disabled },
    );
  if (!accounts.length) return footer("등록된 계정 없음", "", "add-account", "계정 등록", { cls: "word" });
  return footer(
    total() + "/3",
    !total() && !s.slots.some((c) => canRun(s, c) || c.opening)
      ? "계정 선택 또는 로그인 필요"
      : "실행 중인 클라 수",
    "all",
    "클라 전체 실행",
    { disabled },
  );
}
const notices = [
  ["12.29", "운영 권한 관련 추가 및 개선 대책 안내"],
  ["12.29", "크리스마스 이벤트 접속 보상 미지급 안내"],
  ["12.26", "운영 권한 캐릭터 및 상단 관련 추가 안내"],
  ["12.23", "[추가]운영자 아이디 및 상단 이용 관련 안내"],
  ["12.21", "태왕서버 흑풍채 랭킹 관련 안내"],
];
const events = [
  ["~ 1.7", "출석 체크", "오늘 종료"],
  ["~ 1.10", "크리스마스 이벤트", "3일 남음"],
  ["~ 1.31", "신년 이벤트", ""],
];
const patchBusy = (s) =>
  !!s.starting || !!s.recovery || ["patching", "paused", "applying", "verifying"].includes(s.patch);
const folderWork = (s) => !!(s.create?.running || s.create?.deleting);
const workingOn = (s, c) => folderWork(s) && s.create.i === c.i;
const createBlocked = (s, c) =>
  !s.path ||
  !!s.install ||
  patchBusy(s) ||
  !!s.scan ||
  folderWork(s) ||
  busyClient(c) ||
  !!launch ||
  s.slots.some((slot) => slot.auth);
const workName = (t) =>
  clients[t.i] + (t.deleting ? " 폴더 삭제 중" : t.adopting ? " 폴더 검사 중" : " 생성 중");
function workFooter(t) {
  const cancel = !t.deleting;
  return footer(
    t.deleting ? workName(t) : t.pct + "%",
    t.deleting ? "" : workName(t),
    cancel ? "create-cancel" : "build",
    cancel ? "취소" : "폴더 삭제",
    { pct: t.pct, disabled: !cancel, cls: t.deleting ? "word" : "" },
  );
}

function folderKey(path) {
  const parts = [];
  for (const part of path.replaceAll("/", "\\").split("\\")) {
    if (part === "..") {
      if (parts.length > 1) parts.pop();
    } else if (part && part !== ".") parts.push(part.toLowerCase());
  }
  return parts.join("\\");
}
function chooseGame(s, path, valid) {
  const { ownerLabel } = creationCheck({ i: 0, path, original: path });
  if (ownerLabel || !valid) {
    s.rejected = { path, error: ownerLabel || "게임 폴더 아님" };
    return;
  }
  s.rejected = null;
  folder(s, path[0]);
}
function firstPath(s, c) {
  if (c.path || c.remembered) return c.path || c.remembered;
  const base = s.path + (c.i + 1);
  const found = [base, base + "_CreatedByStation"].filter(
    (p) => s.folders.get(folderKey(p))?.kind === "valid",
  );
  return found.find((p) => s.folders.get(folderKey(p)).version === s.slots[0].version) || found[0] || base;
}
function openCreate(s, i) {
  const c = s.slots[i],
    path = firstPath(s, c);
  if (c.folderFailure) {
    s.create = { ...c.folderFailure };
    return s.create;
  }
  if (c.path) {
    const key = folderKey(c.path),
      entry = s.folders.get(key);
    if (!entry || entry.kind === "valid")
      s.folders.set(key, { kind: "valid", copy: entry?.copy ?? false, version: c.version });
  }
  return (s.create = { i, changing: !!(c.path || c.remembered), path, original: path, copy: false, pct: 0 });
}
function previewFolder(hash) {
  const s = game,
    i = ["create-inside-other", "create-taken", "create-failed", "create-failed-space"].includes(hash)
      ? 2
      : 1;
  if (hash === "create-station") {
    s.folders.set(folderKey(s.path + "2"), { kind: "valid", copy: true, version: 34801 });
    s.folders.set(folderKey(s.path + "2_CreatedByStation"), { kind: "valid", copy: false, version: 34803 });
    openCreate(s, i);
    return;
  }
  const t = openCreate(s, i);
  const special = {
    "create-main": s.path,
    "create-taken": s.slots[1].path,
    "create-inside": s.path + "\\Gersang2",
    "create-inside-other": s.slots[1].path + "\\Games",
    "create-parent": "D:\\",
    "folder-confirm-deep": "D:\\Games\\" + "거상설치폴더".repeat(9) + "테스트폴더2",
    "folder-confirm-long": "E:\\" + "게임 설치 폴더\\".repeat(9) + "Gersang2",
  };
  if (!t.changing) t.path = t.original = special[hash] || pathAt("E") + (i + 1);
  const empty = [
    "create-live",
    "create-low",
    "create-none",
    "create-failed",
    "create-failed-space",
    "create-denied",
    "create-format",
    "create-main-old",
    "create-background",
  ];
  const kind = empty.includes(hash)
    ? "none"
    : {
        "create-unreadable": "unreadable",
        "create-broken": "broken",
        "folder-confirm-broken": "broken",
        "create-other": "other",
        "create-empty": "empty",
        "create-removed": "removed",
      }[hash] || "valid";
  s.folders.set(folderKey(t.path), {
    kind,
    copy: hash !== "create-linked",
    version: hash === "create-old" ? 34801 : 34803,
  });
  t.denied = hash === "create-denied";
  t.format = hash === "create-format";
  t.low = t.copy = hash === "create-low" || hash === "create-failed-space";
  t.confirm = hash.startsWith("folder-confirm");
  t.adopting = hash === "create-adopting" || hash === "create-adopt-failed";
  t.failed = hash === "create-failed" || hash === "create-adopt-failed" || hash === "create-failed-space";
  t.running = hash === "create-adopting" || hash === "create-background";
  t.background = hash === "create-background";
  t.pct = t.failed ? 60 : t.running ? 36 : 0;
  t.deleting = hash === "folder-deleting" ? Date.now() + 900 : 0;
  t.deleteFailed = hash === "folder-delete-failed";
  if (hash === "create-live") game.slots[0].live = true;
  if (t.deleteFailed) rememberFailure(t, true);
  if (hash === "create-removed") {
    t.freed = 18.7;
    t.removedKey = folderKey(t.path);
    s.folders.delete(t.removedKey);
  }
  if (hash === "create-main-old") {
    s.slots[0].version = 34801;
    s.slots[0].update = "needed";
    s.patch = "new";
    s.folders.set(folderKey(s.path + "2"), { kind: "valid", copy: false, version: 34801 });
  }
}
function installPath(s, path) {
  const files = s.partial.get(folderKey(path)) || 0;
  s.install = { path, files, mode: "check", kind: files ? "resume" : "none" };
}
function installation(t) {
  const adopt = t.kind === "existing",
    other = ["other", "unreadable"].includes(t.kind),
    low = t.low && !adopt,
    denied = t.kind === "denied",
    resume = t.kind === "resume";
  const n = Number(other) + Number(!!low) + Number(denied);
  const value =
    {
      existing: "기존 게임 폴더",
      other: "다른 파일이 있는 폴더",
      empty: "빈 폴더",
      unreadable: "폴더 확인 불가",
      resume: "설치하던 폴더",
    }[t.kind] || "없음";
  const note = t.confirm
    ? "폴더 삭제 여부 선택 필요"
    : n
      ? "게임 설치 폴더 변경 필요"
      : adopt
        ? ""
        : resume
          ? ((17.4 * t.files) / 62807).toFixed(1) + " GB / 17.4 GB 다운로드 완료"
          : "18.7 GB";
  return {
    path: t.path,
    pathError: denied ? "쓰기 권한 없음" : "",
    drive: check("사용 가능"),
    space: check(low ? "2.0 GB 부족" : "160 GB", low),
    found: { ...check(value, other), deleting: !!t.deleting, removable: resume },
    off: t.deleting ? "폴더 삭제 중" : null,
    foot: footer(
      t.deleting ? "폴더 삭제 중" : n ? "검사 오류 " + n + "건" : "준비 완료",
      t.deleting ? "" : note,
      "install",
      t.deleting ? "폴더 삭제" : adopt ? "기존 폴더 사용" : resume ? "설치 재개" : "설치",
      { cls: n ? "word warn" : "word", disabled: !!(n || t.deleting) },
    ),
  };
}
function check(text, bad = false) {
  return { text, bad: !!bad };
}
function creationCheck(t) {
  const key = folderKey(t.path),
    entry = game.folders.get(key);
  const slot = game.slots[t.i],
    own = !!slot.path && folderKey(slot.path) === key;
  let ownerLabel = "";
  for (const c of game.slots) {
    const path = (!c.i ? game.path : c.path) || c.remembered;
    if (!path) continue;
    const owner = folderKey(path),
      label = c.name + " 폴더";
    if (key === owner && t.i !== c.i) ownerLabel = label;
    else if (key.startsWith(owner + "\\")) ownerLabel = label + " 내부";
    else if (owner.startsWith(key + "\\")) ownerLabel = label + " 포함";
    if (ownerLabel) break;
  }
  const readFailed = t.failed && t.adopting;
  const kind =
    entry?.kind === "unreadable"
      ? "unreadable"
      : ownerLabel
        ? "protected"
        : t.removedKey === key
          ? "removed"
          : entry?.kind || "none";
  const adopt = kind === "valid",
    broken = kind === "broken",
    removable = !readFailed && (adopt || broken);
  const invalid = !!readFailed || !["none", "empty", "removed", "valid"].includes(kind);
  const original = key === folderKey(t.original);
  const lowSpace = !adopt && original && t.low && (t.copy || t.noSpace);
  const denied = original && t.denied,
    format = !adopt && original && t.format && !t.copy;
  const problems = [invalid, lowSpace, denied, format].filter(Boolean).length;
  const main = game.slots[0];
  const needsMain =
    !adopt && !invalid && (main.live ? "본클 종료 필요" : main.update ? "본클 패치 필요" : "");
  const note = t.confirm
    ? "폴더 삭제 여부 선택 필요"
    : t.deleting
      ? "폴더 삭제 중"
      : broken
        ? "클라 폴더 변경 또는 삭제 필요"
        : invalid || denied || (original && t.low && (t.format || t.noSpace))
          ? "클라 폴더 변경 필요"
          : lowSpace || format
            ? "생성 방식 또는 클라 폴더 변경 필요"
            : needsMain || adopt
              ? ""
              : t.copy
                ? "18.7 GB"
                : "0.1 GB";
  const value = readFailed
    ? "폴더 확인 불가"
    : {
        protected: ownerLabel,
        unreadable: "폴더 확인 불가",
        none: "없음",
        empty: "빈 폴더",
        valid: own ? "현재 " + slot.name + " 폴더" : "기존 클라 폴더",
        broken: "손상된 클라 폴더",
        other: "다른 파일이 있는 폴더",
        removed: "삭제 완료",
      }[kind];
  return {
    entry,
    ownerLabel,
    adopt,
    removable,
    invalid,
    lowSpace,
    denied,
    format,
    problems,
    note,
    needsMain,
    value,
    original,
  };
}
function create(s) {
  const t = s.create;
  const {
    entry,
    adopt,
    removable,
    invalid,
    lowSpace,
    denied,
    format,
    problems,
    note,
    needsMain,
    value,
    original,
  } = creationCheck(t);
  const busy = folderWork(s) || !!s.scan;
  const free =
    (original && t.low ? 17.5 : 160) +
    (t.removedKey?.slice(0, 2) === folderKey(t.path).slice(0, 2) ? t.freed || 0 : 0);
  const bar = t.running
    ? workFooter(t)
    : t.deleting
      ? footer("폴더 삭제 중", "", "build", "폴더 삭제", { cls: "word", disabled: true })
      : t.deleteFailed
        ? footer("폴더 삭제 실패", t.confirm ? note : "다른 프로그램에서 파일 사용 중", "build", "생성", {
            cls: "word bad",
            disabled: true,
            failed: true,
          })
        : t.failed && !warningOnly(t)
          ? footer(
              t.adopting ? "클라 폴더 검사 실패" : "클라 생성 실패",
              t.adopting ? "클라 폴더 읽기 실패" : "다른 프로그램에서 파일 사용 중",
              "build",
              "다시 시도",
              { cls: "word bad", pct: t.pct, disabled: busy || !!needsMain, failed: true },
            )
          : footer(
              problems ? "검사 오류 " + problems + "건" : needsMain || "준비 완료",
              note,
              "build",
              adopt ? "기존 폴더 사용" : "생성",
              {
                cls: problems || needsMain ? "word warn" : "word",
                disabled: !!(problems || needsMain || busy),
              },
            );
  const off = busy ? (t.deleting ? "폴더 삭제 중" : taskReason(s)) : null;
  return {
    slot: t.i,
    changing: !!t.changing,
    path: t.path,
    pathError: denied ? "쓰기 권한 없음" : "",
    method: (adopt ? entry.copy : t.copy) ? "copy" : "link",
    methodOff: off || (adopt ? "기존 클라 폴더의 생성 방식 유지" : null),
    drive: check(format ? "용량 절약 사용 불가" : "사용 가능", format),
    space: check(lowSpace ? "1.2 GB 부족" : free + " GB", lowSpace),
    found: { ...check(value, invalid), removable, deleting: !!t.deleting },
    off,
    foot: bar,
  };
}
function savePositions() {
  game.slots.forEach((c, i) => {
    if (c.live) c.position = `${i * 360 + 40}, ${i * 80 + 40}  /  1024 × 768`;
  });
}
function startClient(c) {
  c.failed = false;
  c.wrong = false;
  if (!account(c.id).ok) {
    c.auth = "pending";
    c.until = Date.now() + 900;
    return;
  }
  c.auth = null;
  c.opening = Date.now() + 1500;
  c.failNext = takeFault("run");
}
function stopLaunch() {
  const active = launch.active;
  launch = null;
  finishClient(active, true);
}
function nextClient() {
  while (launch?.queue.length) {
    const c = launch.queue.shift();
    if (canRun(game, c)) {
      launch.active = c;
      startClient(c);
      return;
    }
  }
  launch = null;
}
function finishClient(c, cancel = false) {
  c.opening = 0;
  c.auth = null;
  c.failed = !cancel && c.failNext;
  c.live = !cancel && !c.failed;
  if (c.live && c.position && options.move) c.applied = c.position;
  if (launch?.active === c) nextClient();
}
setInterval(() => {
  if (!game) return;
  const s = game,
    t = s.create;
  let update = false;
  for (const a of accounts) {
    if (a.auth === "pending" && Date.now() >= a.until) {
      a.auth = null;
      a.ok = true;
      update = true;
    }
  }
  if (s.install?.deleting && Date.now() >= s.install.deleting) {
    const path = s.install.path;
    s.partial.delete(folderKey(path));
    s.lastInstall = null;
    if (page === 0) installPath(s, path);
    else s.install = null;
    update = true;
  }
  if (s.install?.mode === "ing" && Date.now() >= (s.install.begin || 0)) {
    const t = s.install;
    t.files = Math.min(62807, t.files + 1400);
    if (t.files >= 62807) {
      s.partial.delete(folderKey(t.path));
      s.lastInstall = null;
      folder(s, t.path[0]);
      s.install = null;
      update = true;
    } else update = true;
  }
  for (const c of s.slots) {
    if (c.auth === "pending" && Date.now() >= c.until) {
      const a = account(c.id);
      if (a.otp) c.auth = "otp";
      else {
        a.ok = true;
        startClient(c);
      }
      update = true;
    }
    if (c.opening && Date.now() >= c.opening) {
      finishClient(c);
      update = true;
    }
  }
  if (s.scan) {
    const scan = s.scan;
    scan.pct = Math.min(100, scan.pct + 3);
    if (scan.pct === 100) {
      s.scan = null;
      for (const c of damaged(s)) c.problem = "";
      if (takeFault("damage")) breakFiles(registered(s)[1] || s.slots[0]);
      if (!damaged(s).length) notice(s, "게임 파일 이상 없음", "62,807개 확인");
      update = true;
    } else update = true;
  }
  if (s.checkedUntil && Date.now() >= s.checkedUntil) {
    s.checkedUntil = 0;
    update = page === 0 || update;
  }
  if (s.refresh && Date.now() >= s.refresh) {
    s.refresh = 0;
    s.versionFailed = false;
    s.checked = now();
    if (!s.scan && !folderWork(s)) assess(s);
    update = true;
  }
  if (t?.deleting && Date.now() >= t.deleting) {
    const slot = s.slots[t.i],
      result = creationCheck(t),
      key = folderKey(t.path);
    t.deleting = 0;
    if (result.removable && !takeFault("delete")) {
      t.freed = result.entry.copy ? 18.7 : 0.1;
      t.removedKey = key;
      s.folders.delete(key);
      if (slot.path && key === folderKey(slot.path)) {
        slot.folderBroken = false;
        slot.folderFailure = null;
        slot.path = "";
        slot.remembered = "";
        slot.update = null;
        slot.failed = false;
        t.changing = false;

        slot.problem = "";
        slot.damage = null;
        slot.skipped = slot.renewed = slot.cleaned = false;
        assess(s);
      } else if (slot.path) {
        t.path = t.original = slot.path;
        t.changing = true;
      }

      if (t.background) s.create = null;
    } else if (result.removable) rememberFailure(t, true);
    else if (t.background) s.create = null;
    update = true;
  }
  if (t?.running) {
    t.pct = Math.min(t.pct + 6, 100);
    if (t.pct === 60 && takeFault(t.adopting ? "adopt" : "create")) {
      rememberFailure(t, false);
      update = true;
    } else if (t.pct === 100) {
      const slot = s.slots[t.i],
        key = folderKey(t.path),
        entry = s.folders.get(key);
      const sameFolder = t.adopting && slot.path && folderKey(slot.path) === key;
      slot.folderFailure = null;
      slot.folderBroken = false;
      slot.path = t.path;
      slot.remembered = "";
      slot.version = t.adopting ? entry.version : 34803;
      s.folders.set(key, { kind: "valid", copy: t.adopting ? entry.copy : t.copy, version: slot.version });
      if (!sameFolder) {
        slot.update = null;
        slot.problem = "";
        slot.damage = null;
        slot.skipped = slot.renewed = slot.cleaned = false;
        assess(s);
      }
      s.create = null;
      update = true;
    } else update = true;
  }
  const oldPct = s.pct;
  if (tickTransfer(s)) update = true;
  else if (oldPct !== s.pct) update = true;
  if (s.closing && !closeAfter(s)) {
    finishClose(s);
    if (game) render();
    return;
  }
  if (update) render(true);
}, 200);
function action(cmd, i, arg) {
  const s = game,
    t = s.create || s.install,
    c = s.slots[i];
  switch (cmd) {
    case "run":
      if (canRun(s, c)) startClient(c);
      break;
    case "cancel-run":
      if (launch?.active === c) stopLaunch();
      else finishClient(c, true);
      break;
    case "stop-all":
      stopLaunch();
      break;
    case "all":
      launch = { queue: s.slots.filter((item) => canRun(s, item)) };
      nextClient();
      break;
    case "check-files":
      if (scanBlock(s)) return;
      if (s.repair) resetTransfer(s);
      s.scan = { pct: 0 };
      s.checkedUntil = 0;
      page = 0;
      break;
    case "scan-cancel":
      s.scan = null;
      break;
    case "patch":
      startTransfer(s);
      break;
    case "recover":
      beginRecovery(s, s.recovery.i);
      break;
    case "install-stop":
      s.partial.set(folderKey(s.install.path), s.install.files);
      s.lastInstall = s.install.path;
      s.install = null;
      break;
    case "install-check":
      s.rejected = null;
      installPath(s, s.lastInstall || pathAt());
      break;
    case "install-path":
      installPath(s, pathAt(s.install.path.startsWith("D:") ? "E" : "D"));
      break;
    case "install":
      if (s.install.kind === "existing") {
        folder(s, s.install.path[0]);
        s.install = null;
      } else if (s.install.kind !== "other" && !s.install.low) {
        s.install.mode = "ing";
        s.install.begin = Date.now() + 600;
      }
      break;
    case "install-toggle":
      s.install.begin = 0;
      s.install.mode = s.install.mode === "ing" ? "paused" : "ing";
      break;
    case "folder":
      chooseGame(s, pathAt(), true);
      break;
    case "set-folder":
      chooseGame(s, pathAt(s.path.startsWith("D:") ? "E" : "D"), true);
      break;
    case "create":
      if (createBlocked(s, c)) return;
      openCreate(s, i);
      s.rejected = null;
      page = 0;
      break;
    case "method":
      if (!s.scan && !folderWork(s) && !creationCheck(t).adopt) {
        t.copy = arg === "copy";
        t.failed = false;
        t.confirm = false;
      }
      break;
    case "erase-folder":
      if (!t || folderWork(s) || s.scan || (s.install ? t.kind !== "resume" : !creationCheck(t).removable))
        return;

      if (s.create) s.slots[t.i].folderFailure = null;
      t.confirm = false;
      t.deleting = Date.now() + 900;
      t.failed = false;
      t.deleteFailed = false;
      t.pct = 0;
      break;

    case "change": {
      if (folderWork(s)) return;
      const alt = pathAt(t.original.startsWith("D:") ? "E" : "D") + (t.i + 1);
      t.path = t.path === t.original ? alt : t.original;
      t.confirm = false;
      t.failed = false;
      t.deleteFailed = false;
      t.pct = 0;
      break;
    }
    case "create-cancel":
      if (!t?.running) return;
      t.running = false;
      if (t.background) s.create = null;
      t.pct = 0;
      break;
    case "build": {
      const result = creationCheck(t);
      if (
        !t ||
        folderWork(s) ||
        s.scan ||
        (result.problems && !(t.failed && t.adopting && result.adopt && result.problems === 1)) ||
        result.needsMain
      )
        return;
      s.slots[t.i].folderFailure = null;
      t.adopting = result.adopt;
      t.running = true;
      t.pct = 0;
      t.failed = false;
      break;
    }
  }
  render();
}
const homepage = { url: "https://www.gersang.co.kr/" };
let transfer, codeClipboard;
const exampleCode = "GS1-DEMO-ACCOUNTS-PRESETS-LINKS-KEYS-MOUSE-TARGETS";
const outsideCode = "GS1-DEMO-OUTSIDE";
const expiredCode = "GS1-DEMO-EXPIRED";
function exampleSettings(outside = false) {
  return {
    expires: calendarDay(7),
    accounts: ["예시 본캐", "예시 부캐", "예시 창고"].map((name, i) => ({
      id: i + 1,
      name,
      user: ["demo_A", "demo_B", ""][i],
      saved: i < 2,
    })),
    sets: [
      { id: 1, name: "사냥", slots: [1, 2, null] },
      { id: 2, name: "생산", slots: [3, 1, null] },
    ],
    selected: 1,
    links: ["출석 체크", "이벤트", "공지사항"].map((name, i) =>
      outside && i === 2
        ? {
            id: 3,
            name: "예시 게시판",
            url: "https://community.example.invalid/board/announcements/demo-notice-for-preview",
          }
        : { id: i + 1, name, url: homepage.url + ["attendance", "event", "notice"][i] },
    ),
    keys: ["F9", "Shift", "Alt + 1", "Alt + 2", "Alt + 3", "F10"],
    targets: [true, false, true],
  };
}
function portableSettings() {
  return {
    expires: transfer.expires,
    accounts: accounts.map(({ id, name, user, saved }) => ({ id, name, user, saved: !!saved })),
    sets,
    selected: currentSet.id,
    links,
    keys: options.keys,
    targets: options.targets,
  };
}
function applySettings(data) {
  accounts = data.accounts.map((a) => ({ ...a, ok: false, temporary: cafe && a.saved }));
  sets = data.sets;
  currentSet = sets.find((t) => t.id === data.selected);
  links = data.links;
  options.keys = data.keys;
  options.targets = data.targets;
  const next = (items) => 1 + Math.max(0, ...items.map((t) => t.id));
  nextId = next(accounts);
  nextSet = next(sets);
  linkId = next(links);
  launch = null;
  for (const c of game.slots)
    Object.assign(c, {
      id: currentSet.slots[c.i],
      auth: null,
      opening: 0,
      wrong: false,
      failed: false,
      failNext: false,
    });
}
function calendarDay(delta = 0) {
  const d = new Date();
  d.setDate(d.getDate() + delta);
  return [
    d.getFullYear(),
    String(d.getMonth() + 1).padStart(2, "0"),
    String(d.getDate()).padStart(2, "0"),
  ].join("-");
}
const untilLabel = (date) => (date ? date + "까지" : "무기한");
async function codeKey(secret, salt) {
  const material = await crypto.subtle.importKey("raw", new TextEncoder().encode(secret), "PBKDF2", false, [
    "deriveKey",
  ]);
  return crypto.subtle.deriveKey(
    { name: "PBKDF2", hash: "SHA-256", iterations: 600000, salt },
    material,
    { name: "AES-GCM", length: 256 },
    false,
    ["encrypt", "decrypt"],
  );
}
async function lockSettings(secret) {
  const salt = crypto.getRandomValues(new Uint8Array(16)),
    iv = crypto.getRandomValues(new Uint8Array(12));
  const payload = new TextEncoder().encode(JSON.stringify(portableSettings()));
  const sealed = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, await codeKey(secret, salt), payload);
  return (
    "GS1-" +
    btoa(Array.from([...salt, ...iv, ...new Uint8Array(sealed)], (v) => String.fromCharCode(v)).join(""))
  );
}
async function unlockSettings(code, secret) {
  if (code === exampleCode || code === outsideCode || code === expiredCode) {
    if (secret !== ["Paint", "!7x", "#Q"].join("")) return null;
    const data = exampleSettings(code === outsideCode);
    if (code === expiredCode) data.expires = calendarDay(-1);
    return data;
  }
  const bytes = Uint8Array.from(atob(code.slice(4)), (c) => c.charCodeAt(0));
  const key = await codeKey(secret, bytes.slice(0, 16));
  const plain = await crypto.subtle.decrypt(
    { name: "AES-GCM", iv: bytes.slice(16, 28) },
    key,
    bytes.slice(28),
  );
  return JSON.parse(new TextDecoder().decode(plain));
}
function codeProblem(code) {
  if (code === exampleCode || code === outsideCode || code === expiredCode || code === codeClipboard)
    return "";
  return /^GS(?!1-)\d+-.+/.test(code) ? "지원하지 않는 코드 버전" : "설정 코드 아님";
}
function loginWord(a) {
  return a.auth === "otp"
    ? state("OTP 입력", "triangle-alert", "warn")
    : a.auth === "pending"
      ? state("로그인 중", "loader")
      : a.ok
        ? state("로그인 완료", "check", "good")
        : state("로그인 필요", "triangle-alert", "warn");
}
// Keep mutable fixtures private to the simulator. Every notification is a detached value.
let revision = 0,
  epoch = 0;
export function generation() {
  return epoch;
}
function snapshot() {
  const s = game;
  currentSet.slots = s.slots.map((c) => c.id);
  const news = (items) =>
    items.map(([date, title, due], i) => ({
      date,
      title: !i && s.long ? title.repeat(10) : title,
      due: due || "",
      dueTone: i ? "warn" : "bad",
      fresh: !i,
      id: i + 1,
      url: homepage.url + (due ? "event" : "notice"),
    }));
  return structuredClone({
    revision: ++revision,
    pc: choosing ? null : cafe ? "cafe" : "home",
    app: {
      version: "1.0.0",
      update: update || (updateAvailable ? { state: "offered", version: "1.0.1", percent: 0 } : null),
    },
    closing: s.closing || "",
    settings: { ...options, theme },
    accounts: accounts.map((a) => {
      const c = assigned(a.id);
      return {
        id: a.id,
        name: a.name,
        user: a.user || "",
        saved: !!a.saved,
        login: a.auth || (a.ok ? "in" : "out"),
        word: loginWord(a),
        slot: c?.i ?? null,
        busy: !!c && busyClient(c),
        otpError: a.wrong || c?.wrong ? "OTP 불일치" : "",
      };
    }),
    presets: sets.map((t) => ({ id: t.id, name: t.name, accounts: t.slots })),
    preset: currentSet.id,
    presetsOff: s.slots.some(busyClient) ? "클라 사용 중" : null,
    links,
    versions: {
      main: s.path ? String(s.slots[0].version) : null,
      latest: s.versionFailed ? null : "34803",
      at: s.checked,
      asking: !!s.refresh,
    },
    news: { notices: news(notices), events: s.emptyEvents ? [] : news(events), state: "ready" },
    clients: s.slots.map((c) => client(s, c)),
    foot: clientFoot(s),
    mark: hasProblem(s) ? "failed" : needsMark(s) ? "waiting" : "",
    create: s.create && !s.create.background ? create(s) : null,
    install: s.install?.mode === "check" ? installation(s.install) : null,
    folders: s.slots.map((c) => ({
      path: workingOn(s, c)
        ? s.create.path
        : (!c.i && (s.rejected?.path || s.install?.path)) || c.path || c.remembered || "",
      error:
        (!c.i && s.rejected?.error) ||
        (c.remembered ? (c.i ? "클라 폴더 없음" : "게임 폴더 없음") : c.folderBroken ? "클라 폴더 손상" : ""),
      makes: !!c.i && !c.path && !c.remembered && !workingOn(s, c),
      off: (c.i ? createBlocked(s, c) : isBusy(s))
        ? taskReason(s) || (!s.path ? "게임 폴더 선택 필요" : "클라 사용 중")
        : null,
    })),
    checkOff: scanBlock(s) || null,
    positions: {
      save: total() ? null : "실행 중인 클라 없음",
      restore: s.slots.some((c) => c.live && c.position)
        ? null
        : total()
          ? "저장된 게임 창 위치 없음"
          : "실행 중인 클라 없음",
      of: s.slots.map((c) => c.position || null),
    },
    loginsKept: accounts.some((a) => a.saved || a.ok || a.auth) || s.slots.some((c) => c.auth),
  });
}
let sink,
  manualDraw = false;
export function direct() {
  return manualDraw;
}
function render(automatic = false) {
  manualDraw = !automatic;
  try {
    if (sink) sink(snapshot());
  } finally {
    manualDraw = false;
  }
}
function use(t) {
  currentSet = t;
  game.slots.forEach((c, i) => {
    c.id = t.slots[i];
    c.failed = false;
  });
}
function assign(i, id) {
  const old = assigned(id);
  if (old) old.id = i === null ? null : game.slots[i].id;
  if (i !== null) game.slots[i].id = id;
}
function verifyOtp(id, code) {
  const a = account(id),
    c = assigned(id),
    owner = c?.auth === "otp" ? c : a;
  if (code !== null && (!/^\d{8}$/.test(code) || code === "00000000")) {
    owner.wrong = true;
    return;
  }
  owner.auth = null;
  owner.wrong = false;
  if (code) a.ok = true;
  if (owner === c) {
    if (code) startClient(c);
    else launch = null;
  }
}
const pause = () => new Promise((done) => setTimeout(done, 1000));
let imported = null;
export const api = {
  watch(show) {
    sink = show;
    render();
    return () => {
      sink = null;
    };
  },
  drawn() {
    preview(hash);
  },
  minimize() {
    hidden = "min";
  },
  close() {
    if (game.closing) return;
    if (!cafe && options.tray) hidden = "tray";
    else if (closeAfter(game)) {
      game.closing = closeAfter(game);
      page = 0;
    } else finishClose(game);
    render();
  },
  async setPc(pc) {
    cafe = pc === "cafe";
    choosing = false;
    hidden = null;
    if (cafe) {
      forgetLogins();
      options.tray = options.start = options.download = false;
    }
    render();
  },
  async wipeLogins() {
    forgetLogins();
    render();
  },
  async setSettings(change) {
    if (change.theme) theme = change.theme;
    Object.assign(options, change);
    render();
  },
  async setKey(i, combo) {
    if (combo && options.keys.some((k, j) => j !== i && k === combo))
      return { ok: false, problem: "단축키 중복" };
    options.keys[i] = combo;
    render();
    return { ok: true };
  },
  async choosingKey() {},
  async addAccount({ name, user, password }, slot) {
    const id = nextId++;
    accounts.push({ name, id, user, saved: !cafe && !!password });
    assign(slot ?? game.slots.find((c) => c.path && !c.id && !busyClient(c))?.i ?? null, id);
    render();
    return id;
  },
  async renameAccount(id, name) {
    account(id).name = name;
    render();
  },
  async setUser(id, user) {
    Object.assign(account(id), { user, ok: false, auth: null });
    render();
  },
  async setPassword(id, password) {
    Object.assign(account(id), { saved: !!password, ok: false, auth: null });
    render();
  },
  async removeAccount(id) {
    assign(null, id);
    accounts = accounts.filter((a) => a.id !== id);
    for (const t of sets) t.slots = t.slots.map((n) => (n === id ? null : n));
    render();
  },
  async assign(i, id) {
    assign(i, id);
    render();
  },
  async login(id) {
    const a = account(id);
    if (!saved(a)) return api.openSite({ account: id });
    Object.assign(a, { auth: a.otp ? "otp" : "pending", until: Date.now() + 900, wrong: false });
    render();
  },
  async sendOtp(id, code) {
    verifyOtp(id, code);
    render();
  },
  async cancelOtp(id) {
    verifyOtp(id, null);
    render();
  },
  async addPreset() {
    let n = 1;
    while (sets.some((t) => t.name === String(n))) n++;
    const t = { id: nextSet++, name: String(n), slots: [null, null, null] };
    sets.push(t);
    use(t);
    render();
    return t.id;
  },
  async usePreset(id) {
    use(sets.find((t) => t.id === id));
    render();
  },
  async renamePreset(id, name) {
    sets.find((t) => t.id === id).name = name;
    render();
  },
  async removePreset(id) {
    sets = sets.filter((t) => t.id !== id);
    use(sets[0]);
    render();
  },
  async addLink(name, url) {
    let id = linkId++;
    links.push({ id, name, url });
    render();
    return id;
  },
  async changeLink(id, part) {
    Object.assign(
      links.find((l) => l.id === id),
      part,
    );
    render();
  },
  async removeLink(id) {
    links = links.filter((l) => l.id !== id);
    render();
  },
  async openSite(at) {
    window.open("site.html?color=" + theme + "&" + new URLSearchParams(at), "homepage");
  },
  async askVersion() {
    game.refresh = Date.now() + 650;
    render();
  },
  async client(i, does) {
    if (does === "sign") return api.login(game.slots[i].id);
    action(does, i);
  },
  async foot(does) {
    action(
      {
        "run-all": "all",
        "patch-pause": "patch",
        "install-open": "install-check",
        "install-pause": "install-toggle",
        create: "build",
      }[does] || does,
    );
  },
  async checkFiles() {
    action("check-files");
  },
  async pickGame() {
    action("set-folder");
  },
  async openCreate(i) {
    action("create", i);
  },
  async pickCreate() {
    action("change");
  },
  async setMethod(m) {
    action("method", 0, m);
  },
  async deleteCreate() {
    action("erase-folder");
  },
  async pickInstall() {
    action("install-path");
  },
  async deleteInstall() {
    action("erase-folder");
  },
  async leave() {
    leaveCreate();
    game.rejected = null;
    if (game.install?.mode === "check" && !game.install.deleting) game.install = null;
    render();
  },
  async savePositions() {
    savePositions();
    render();
  },
  async restorePositions() {
    for (const c of game.slots) if (c.live) c.applied = c.position;
  },
  async updateApp() {
    updateAvailable = false;
    update = { state: "downloading", percent: 37, version: "1.0.1" };
    render();
    await pause();
    update.state = "ready";
    render();
  },
  async exportCode(pass, days) {
    if (accounts.some((a) => a.saved) && pass === "Stone!5v#Z")
      return { ok: false, problem: "계정 비밀번호와 동일" };
    transfer = { expires: days ? calendarDay(days) : null };
    [codeClipboard] = await Promise.all([lockSettings(pass), pause()]);
    return { ok: true };
  },
  async pasteCode() {
    return codeClipboard || exampleCode;
  },
  async readCode(code, pass) {
    const problem = codeProblem(code);
    imported = null;
    if (!hash.includes("import-")) await pause();
    if (problem) return { ok: false, problem: { field: "code", text: problem } };
    const d = await unlockSettings(code, pass).catch(() => null);
    if (!d) return { ok: false, problem: { field: "pass", text: "암호 불일치" } };
    if (d.expires && d.expires < calendarDay())
      return { ok: false, problem: { field: "code", text: "유효 기간 만료" } };
    imported = d;
    return {
      ok: true,
      review: {
        accounts: d.accounts.length,
        passwords: d.accounts.filter((a) => a.saved).length,
        presets: d.sets.length,
        links: d.links.length,
        keys: d.keys.filter(Boolean).length,
        targets: clients.filter((_, i) => d.targets[i]).join(", ") || "미지정",
        until: untilLabel(d.expires),
        outside: d.links
          .map((l) => ({ ...l, host: new URL(l.url).hostname }))
          .filter((l) => !/(^|\.)gersang\.co\.kr$/i.test(l.host)),
      },
    };
  },
  async dropCode() {
    imported = null;
  },
  async applyCode() {
    if (imported) applySettings(imported);
    imported = null;
    render();
  },
};

// Expose fixture controls only in the browser preview build.
let hash = location.hash.slice(1);
reset(hash);
export function navigate(n) {
  page = n;
}
export function getPage() {
  return page;
}
function preview(id) {
  const click = (cmd) => document.querySelector('[data-do="' + cmd + '"]')?.click();
  const fill = (selector, value) => {
    const el = document.querySelector(selector);
    if (!el) return;
    el.focus();
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const actions = {
    "settings-link-delete": "delete-link:1",
    "account-delete": "delete:3",
    "pc-account-delete": "delete:3",
    "settings-pc-on": "environment:cafe",
    "settings-wipe": "wipe",
    "set-rename": "set-rename",
    "set-delete": "delete-set:1",
    "set-delete-long": "delete-set:1",
    picker: "menu:0",
    "account-picker": "client-menu:3",
    "account-edit": "rename:2",
    "account-error": "rename:2",
    "account-password": "secret:1",
    "settings-links-edit": "edit-name:1",
  };
  const later = (fn) =>
    queueMicrotask(() => {
      if (id === hash) fn();
    });
  if (id === "first-pc-focus-home") document.querySelector("[data-do=personal]")?.focus();
  if (id === "pc-account-add") {
    fill("#new-name", "부캐2");
    fill(".new-identity", "sub02");
  }
  if (id === "account-error-add") fill("#new-name", "본캐");
  if (id === "account-password") later(() => fill(".edit-secret", "12345678"));
  if (id === "account-error")
    later(() => {
      fill(".edit-name", "본캐");
      document
        .querySelector(".edit-name")
        ?.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    });
  if (id.endsWith("-key-error"))
    later(() =>
      document
        .querySelector(".key")
        ?.dispatchEvent(new KeyboardEvent("keyup", { code: "AltLeft", bubbles: true })),
    );
  if (id.startsWith("folder-confirm")) click("confirm-folder");
  if (id.startsWith("events")) click("news:1");
  if (id.includes("-key")) click("hotkey:0");
  if (actions[id]) click(actions[id]);
  if (/^(settings-(export|import)|pc-import)/.test(id)) {
    if (id.endsWith("-done")) {
      later(() => window.dispatchEvent(new Event("done-" + (id.includes("export") ? "export" : "import"))));
      return;
    }
    click(id.includes("export") ? "code-export" : "code-import");
    setTimeout(() => {
      if (id !== hash) return;
      if (id.includes("import-") && /-(expired|bad|error)$/.test(id)) {
        fill(
          ".code-text",
          id.endsWith("-expired") ? expiredCode : id.endsWith("-bad") ? "DEMO" : exampleCode,
        );
        fill(".code-lock", id.endsWith("-expired") ? "Paint!7x#Q" : "example");
        later(() => click("code-submit"));
      }
      if (id.includes("import-check")) {
        fill(".code-text", id.endsWith("-outside") ? outsideCode : exampleCode);
        fill(".code-lock", "Paint!7x#Q");
        setTimeout(() => click("code-submit"), 0);
      }
      if (id.endsWith("-custom") || id.endsWith("-custom-error")) {
        click("period:-1");
        setTimeout(() => fill(".expiry-days", id.endsWith("-error") ? "366" : "14"), 0);
      }
      if (id.endsWith("-generated")) click("code-generate");
      if (id.endsWith("-forever")) click("period:0");
      if (id.endsWith("-partial")) fill(".code-lock", "abc2");
      if (id.includes("export") && !id.includes("custom") && /-(met|error|same|busy)$/.test(id)) {
        const sample = id.endsWith("-same") ? "Stone!5v#Z" : "Paint!7x#Q";
        fill(".code-lock", sample);
        fill('[data-lock="1"]', id.endsWith("-error") ? "00000000" : sample);
        if (id.endsWith("-busy") || id.endsWith("-same")) later(() => click("code-submit"));
      }
    }, 0);
  }
}
function showState(id) {
  hash = id;
  epoch++;
  reset(id);
  render();
  preview(id);
}
window.addEventListener("hashchange", () => showState(location.hash.slice(1)));
Object.assign(globalThis, {
  closeConfirmation: () =>
    document.activeElement?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })),
  reason: (b) => b?.dataset.off || "",
  applyColor: render,
  showState,
  reset: showState,
  render,
  creationCheck,
  folderKey,
  setFault,
  takeFault,
  account,
  assigned,
  chooseGame,
  folder,
  openCreate,
  previewFolder,
  previewTransfer,
  targets,
  registered,
  assess,
  fullCopy,
  beginRecovery,
  breakFiles,
  installPath,
  pathAt,
  scanBlock,
  preflight,
  taskReason,
  patchBusy,
  closeAfter,
  savePositions,
  finishClose,
  runLock,
  hasProblem,
  needsMark,
  canRun,
  folderWork,
  leaveCreate,
  clientFoot,
  startTransfer,
  tickTransfer,
  rememberFailure,
  cardState,
  clearAccounts,
  latest,
  downloadEnd,
  clients,
  exampleCode,
  outsideCode,
  expiredCode,
  exampleSettings,
  applySettings,
});
Object.defineProperty(globalThis, "game", {
  configurable: true,
  get: () => game,
  set: (v) => {
    game = v;
  },
});
Object.defineProperty(globalThis, "page", {
  configurable: true,
  get: () => page,
  set: (v) => {
    page = v;
  },
});
Object.defineProperty(globalThis, "theme", {
  configurable: true,
  get: () => theme,
  set: (v) => {
    theme = v;
  },
});
Object.defineProperty(globalThis, "accounts", {
  configurable: true,
  get: () => accounts,
  set: (v) => {
    accounts = v;
  },
});
Object.defineProperty(globalThis, "links", {
  configurable: true,
  get: () => links,
  set: (v) => {
    links = v;
  },
});
Object.defineProperty(globalThis, "sets", {
  configurable: true,
  get: () => sets,
  set: (v) => {
    sets = v;
  },
});
Object.defineProperty(globalThis, "currentSet", {
  configurable: true,
  get: () => currentSet,
  set: (v) => {
    currentSet = v;
  },
});
Object.defineProperty(globalThis, "options", {
  configurable: true,
  get: () => options,
  set: (v) => {
    options = v;
  },
});
Object.defineProperty(globalThis, "launch", {
  configurable: true,
  get: () => launch,
  set: (v) => {
    launch = v;
  },
});
Object.defineProperty(globalThis, "nextId", {
  configurable: true,
  get: () => nextId,
  set: (v) => {
    nextId = v;
  },
});
Object.defineProperty(globalThis, "hidden", {
  configurable: true,
  get: () => hidden,
  set: (v) => {
    hidden = v;
  },
});
Object.defineProperty(globalThis, "cafe", {
  configurable: true,
  get: () => cafe,
  set: (v) => {
    cafe = v;
  },
});
Object.defineProperty(globalThis, "choosing", {
  configurable: true,
  get: () => choosing,
  set: (v) => {
    choosing = v;
  },
});
Object.defineProperty(globalThis, "menu", {
  configurable: true,
  get: () => {
    const cmd = document.querySelector(".select[aria-expanded=true]")?.dataset.do;
    return !cmd ? null : cmd === "theme" ? "theme" : Number(cmd.split(":")[1]);
  },
  set: (v) => {
    menu = v;
  },
});
Object.defineProperty(globalThis, "setConfirm", {
  configurable: true,
  get: () => setConfirm,
  set: (v) => {
    setConfirm = v;
  },
});
Object.defineProperty(globalThis, "adding", {
  configurable: true,
  get: () => adding,
  set: (v) => {
    adding = v;
  },
});
Object.defineProperty(globalThis, "removing", {
  configurable: true,
  get: () => removing,
  set: (v) => {
    removing = v;
  },
});
Object.defineProperty(globalThis, "transfer", {
  configurable: true,
  get: () => transfer,
  set: (v) => {
    transfer = v;
  },
});
Object.defineProperty(globalThis, "codeClipboard", {
  configurable: true,
  get: () => codeClipboard,
  set: (v) => {
    codeClipboard = v;
  },
});
