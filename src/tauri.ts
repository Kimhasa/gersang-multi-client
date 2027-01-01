// The backend of the app, asked over Tauri. Every command is a function of the Rust side by
// the same name; what it is for is said in `backend.ts`.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { Answer, Backend, SiteBackend } from "./backend";
import type { CodeError, CodeReview } from "./types";

/** Whether the page is in the app, and not in a plain browser. */
export const inApp = "__TAURI_INTERNALS__" in window;

/** A command that has nothing to say but that it is done. One that failed is told to the console: the page shows what is so by the next snapshot either way. */
const tell = (command: string, args?: Record<string, unknown>) =>
  invoke<void>(command, args).catch((problem: unknown) => console.error(command, problem));

/** A command that can be turned down. What it is turned down with is what the page shows. */
const ask = <Problem = string>(command: string, args?: Record<string, unknown>): Promise<Answer<Problem>> =>
  invoke<void>(command, args).then(
    () => ({ ok: true }),
    (problem: Problem) => ({ ok: false, problem }),
  );

/**
 * Shows what the backend says from now on, beginning with what is so now. Of two that cross
 * on the way the older one is left out.
 */
function watch<View extends { revision: number }>(event: string, command: string, show: (view: View) => void) {
  let shown = -1;
  let over = false;
  let stop = () => {};
  const take = (view: View) => {
    if (over || view.revision <= shown) return;
    shown = view.revision;
    show(view);
  };
  void listen<View>(event, ({ payload }) => take(payload)).then((unlisten) => {
    if (over) return unlisten();
    stop = unlisten;
    void invoke<View>(command).then(take);
  });
  return () => {
    over = true;
    stop();
  };
}

export const backend: Backend = {
  watch: (show) => watch("snapshot", "snapshot", show),
  drawn: () => void tell("drawn"),
  minimize: () => void getCurrentWindow().minimize(),
  close: () => void getCurrentWindow().close(),

  setPc: (pc) => tell("set_pc", { pc }),
  wipeLogins: () => tell("wipe_logins"),
  setSettings: (change) => tell("set_settings", { change }),
  setKey: (index, combo) => ask("set_key", { index, combo }),
  choosingKey: (on) => tell("choosing_key", { on }),

  addAccount: (account, slot) => invoke<number>("add_account", { account, slot }),
  renameAccount: (id, name) => tell("rename_account", { id, name }),
  setUser: (id, user) => tell("set_user", { id, user }),
  setPassword: (id, password) => tell("set_password", { id, password }),
  removeAccount: (id) => tell("remove_account", { id }),
  assign: (slot, id) => tell("assign", { slot, id }),
  login: (id) => tell("login", { id }),
  sendOtp: (id, code) => tell("send_otp", { id, code }),
  cancelOtp: (id) => tell("cancel_otp", { id }),

  addPreset: () => invoke<number>("add_preset"),
  usePreset: (id) => tell("use_preset", { id }),
  renamePreset: (id, name) => tell("rename_preset", { id, name }),
  removePreset: (id) => tell("remove_preset", { id }),

  addLink: (name, url) => invoke<number>("add_link", { name, url }),
  changeLink: (id, change) => tell("change_link", { id, change }),
  removeLink: (id) => tell("remove_link", { id }),

  openSite: (at) => tell("open_site", { at }),

  askVersion: () => tell("ask_version"),
  client: (slot, does) => tell("client", { slot, does }),
  foot: (does) => tell("foot", { does }),
  checkFiles: () => tell("check_files"),

  pickGame: () => tell("pick_game"),
  openCreate: (slot) => tell("open_create", { slot }),
  pickCreate: () => tell("pick_create"),
  setMethod: (method) => tell("set_method", { method }),
  deleteCreate: () => tell("delete_create"),
  pickInstall: () => tell("pick_install"),
  deleteInstall: () => tell("delete_install"),
  leave: () => tell("leave"),

  savePositions: () => tell("save_positions"),
  restorePositions: () => tell("restore_positions"),

  exportCode: (pass, days) => ask("export_code", { pass, days }),
  pasteCode: () => invoke<string>("paste_code"),
  readCode: (code, pass) =>
    invoke<CodeReview>("read_code", { code, pass }).then(
      (review) => ({ ok: true, review }),
      (problem: CodeError) => ({ ok: false, problem }),
    ),
  applyCode: () => tell("apply_code"),
  dropCode: () => tell("drop_code"),

  updateApp: () => tell("update_app"),
};

export const site: SiteBackend = {
  watch: (show) => watch("site", "site_view", show),
  fit: (height) => void tell("site_fit", { height }),
  tab: (id) => tell("site_tab", { id }),
  back: () => tell("site_back"),
  reload: () => tell("site_reload"),
  visit: (link) => tell("site_visit", { link }),
  visitAll: () => tell("site_visit_all"),
  external: () => tell("site_external"),
};
