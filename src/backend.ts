// What the pages can ask for. `tauri.ts` asks the backend of the app; `standins/` answers in a
// plain browser, for trying the pages out without it.

import type {
  ClientAct,
  CodeError,
  CodeReview,
  Each,
  FootAct,
  Pc,
  Settings,
  SiteView,
  Slot,
  Snapshot,
} from "./types";

/** A command that can be turned down says why, in words for the field or the place it is about. */
export type Answer<Problem = string> = { ok: true } | { ok: false; problem: Problem };

export type Backend = {
  /** All of what the main window shows, and again whenever any of it changes. Ends with the call it returns. */
  watch(show: (snapshot: Snapshot) => void): () => void;
  /** Says that the page has drawn, so that the window can be shown. */
  drawn(): void;
  /** Puts the window on the taskbar. */
  minimize(): void;
  /** Closes the window: to the tray, or for good, whichever the settings say. */
  close(): void;

  /** Sets what kind of PC this is. From 내 PC to PC방 the logins that are kept are deleted. */
  setPc(pc: Pc): Promise<void>;
  /** Logs every account out and deletes the passwords that are kept. */
  wipeLogins(): Promise<void>;
  setSettings(change: Partial<Omit<Settings, "keys" | "targets">> & { targets?: Each<boolean> }): Promise<void>;
  /** Gives the hotkey `index` the keys `combo`, as in "Ctrl + 1"; "" takes it away. */
  setKey(index: number, combo: string): Promise<Answer>;
  /** While a hotkey is being chosen none of them does anything. */
  choosingKey(on: boolean): Promise<void>;

  /** Adds an account and gives it to `slot`, or to the first client without one. Resolves to its number. */
  addAccount(account: { name: string; user: string; password: string }, slot: Slot | null): Promise<number>;
  renameAccount(id: number, name: string): Promise<void>;
  setUser(id: number, user: string): Promise<void>;
  setPassword(id: number, password: string): Promise<void>;
  removeAccount(id: number): Promise<void>;
  /** Gives the client `slot` the account `id`. `null` for either takes it away. */
  assign(slot: Slot | null, id: number | null): Promise<void>;
  /** Logs an account in: by itself where its password is kept, or with the homepage's window. */
  login(id: number): Promise<void>;
  sendOtp(id: number, code: string): Promise<void>;
  cancelOtp(id: number): Promise<void>;

  /** Adds a preset with what is chosen now, and uses it. Resolves to its number. */
  addPreset(): Promise<number>;
  usePreset(id: number): Promise<void>;
  renamePreset(id: number, name: string): Promise<void>;
  removePreset(id: number): Promise<void>;

  addLink(name: string, url: string): Promise<number>;
  changeLink(id: number, change: { name?: string; url?: string }): Promise<void>;
  removeLink(id: number): Promise<void>;

  /** Opens the homepage's window: at the tab of `account`, and at the page of `link` or `news` in every tab. */
  openSite(at: { account?: number; link?: number; news?: string }): Promise<void>;

  askVersion(): Promise<void>;
  /** The button of a client. `does` is what it said when it was pressed: when that is no longer so, nothing is done. */
  client(slot: Slot, does: ClientAct): Promise<void>;
  /** The button of the band under the clients or under an open screen, in the same way. */
  foot(does: FootAct): Promise<void>;
  checkFiles(): Promise<void>;

  /** Lets the user pick the folder the game is in. */
  pickGame(): Promise<void>;
  /** Opens the screen that makes a client or gives it another folder. */
  openCreate(slot: Slot): Promise<void>;
  pickCreate(): Promise<void>;
  setMethod(method: "link" | "copy"): Promise<void>;
  deleteCreate(): Promise<void>;
  pickInstall(): Promise<void>;
  deleteInstall(): Promise<void>;
  /** Leaves the open screen. What was begun there goes on. */
  leave(): Promise<void>;

  savePositions(): Promise<void>;
  restorePositions(): Promise<void>;

  /** Puts the settings on the clipboard as a code. `days` is `null` for one that does not run out. */
  exportCode(pass: string, days: number | null): Promise<Answer>;
  /** What is on the clipboard, for the field of the code. */
  pasteCode(): Promise<string>;
  readCode(code: string, pass: string): Promise<{ ok: true; review: CodeReview } | { ok: false; problem: CodeError }>;
  /** Replaces the user's settings with those of the code that was read last. */
  applyCode(): Promise<void>;
  /** Forgets the code that was read last. */
  dropCode(): Promise<void>;

  /** Downloads the newer version of the app and starts it. */
  updateApp(): Promise<void>;
};

/** What the page around the homepage can ask for. */
export type SiteBackend = {
  watch(show: (view: SiteView) => void): () => void;
  /** Says how high this page has become, in CSS pixels: the homepage begins right under it. */
  fit(height: number): void;
  tab(id: number): Promise<void>;
  back(): Promise<void>;
  reload(): Promise<void>;
  /** Opens the page of a link in every account's tab. */
  visit(link: number): Promise<void>;
  /** Opens the page that is open here in every account's tab. */
  visitAll(): Promise<void>;
  /** Opens the page in the user's own browser. */
  external(): Promise<void>;
};
