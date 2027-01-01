// What the backend tells the pages. The backend decides what is so, what can be done and why
// something cannot, and says it in words; the pages draw it and keep nothing of it but what
// the user is in the middle of (an open list, a half-typed name, a question to confirm).

/** The icons a state can be drawn with, by their names in `icons.tsx`. */
export type StateIcon =
  | "check"
  | "circle-play"
  | "circle-x"
  | "loader"
  | "log-in"
  | "minus"
  | "pause"
  | "triangle-alert";

export type Tone = "muted" | "ready" | "good" | "warn" | "bad";

/** A state in words, with the icon and the tone it is drawn in. `tip` is what there is to it in full. */
export type Word = { text: string; icon: StateIcon; tone: Tone; tip?: string };

/** Why something cannot be done now, for the tip over its button. `null` where it can be. */
export type Off = string | null;

/** What kind of PC the app is used on. On a PC of a PC방 nothing of the user is kept. */
export type Pc = "home" | "cafe";

/** 0 is 본클, 1 is 2클, 2 is 3클. */
export type Slot = 0 | 1 | 2;

/** One thing of each client, in the order of `Slot`. */
export type Each<T> = [T, T, T];

/** What the main window shows. The backend sends all of it whenever any of it changes. */
export type Snapshot = {
  /** Goes up with every change: what comes late is known by it and not shown. */
  revision: number;
  /** `null` until the user has said what kind of PC this is: the page asks for it first. */
  pc: Pc | null;
  app: { version: string; update: AppUpdate | null };
  /** What is finished before the app closes, in words, once it has been told to. */
  closing: string;
  settings: Settings;
  accounts: Account[];
  presets: Preset[];
  /** The preset in use. */
  preset: number;
  /** Why the presets cannot be changed now. */
  presetsOff: Off;
  links: Link[];
  versions: Versions;
  news: News;
  clients: Each<Client>;
  /** The band under the clients: what is going on and the one thing to do about it. */
  foot: Foot;
  /** The mark on 클라 in the menu: something there waits for the user, or has failed. */
  mark: "" | "waiting" | "failed";
  /** The screen for making a client or giving it another folder, while it is open. */
  create: CreateView | null;
  /** The screen for installing the game, while it is open. */
  install: InstallView | null;
  folders: Each<FolderRow>;
  /** Why the game's files cannot be checked now. */
  checkOff: Off;
  positions: { save: Off; restore: Off; of: Each<string | null> };
  /** Whether anything of a login is kept, so that there is something to delete. */
  loginsKept: boolean;
};

export type AppUpdate = {
  version: string;
  state: "offered" | "downloading" | "ready" | "failed";
  /** Of the download, in percent. */
  percent: number;
};

export type Theme = "light" | "dark" | "system";

export type Settings = {
  theme: Theme;
  /** 윈도우 시작 시 앱 실행 */
  start: boolean;
  /** 앱 창 닫기 시 트레이로 최소화 */
  tray: boolean;
  /** 앱 업데이트 알림 */
  notify: boolean;
  /** 게임 패치 자동 다운로드 */
  download: boolean;
  /** 마우스 가두기 */
  lock: boolean;
  /** 마우스 가두기 적용 대상 */
  targets: Each<boolean>;
  /** 클라 실행 시 위치 복원 */
  move: boolean;
  /** 마우스 가두기 켜기/끄기, 누르는 동안 해제, 본클, 2클, 3클, 순차 전환. "" is none. */
  keys: [string, string, string, string, string, string];
};

export type Account = {
  id: number;
  name: string;
  /** The ID it logs in with. "" where the user has given none. */
  user: string;
  /** Whether its password is kept. The password itself never comes here. */
  saved: boolean;
  login: "out" | "pending" | "otp" | "in";
  /** The same in words: 로그인 필요, 로그인 중, OTP 입력, 로그인 완료, or why it failed. */
  word: Word;
  /** What was wrong with the last OTP: "OTP 불일치". "" where nothing was. */
  otpError: string;
  /** The client it is given to. */
  slot: Slot | null;
  /** Whether that client is in use: the account can then not be taken away. */
  busy: boolean;
};

export type Preset = { id: number; name: string; accounts: Each<number | null> };

export type Link = { id: number; name: string; url: string };

export type Versions = {
  /** Of 본클. `null` without a game folder. */
  main: string | null;
  /** On the server. `null` where it could not be asked. */
  latest: string | null;
  /** When it was asked, as in "12:31". "" before the first time. */
  at: string;
  asking: boolean;
};

export type NewsItem = {
  id: number;
  /** "12.29" of a notice, "~ 1.7" of an event. */
  date: string;
  title: string;
  url: string;
  /** "오늘 종료", "3일 남음". "" where nothing is to be said. */
  due: string;
  dueTone: "warn" | "bad";
  /** Whether it was put up today. */
  fresh: boolean;
};

export type News = { notices: NewsItem[]; events: NewsItem[]; state: "asking" | "ready" | "failed" };

export type ClientAct =
  | "run"
  | "cancel-run"
  /** 창 전환: brings the window of the running game to the front. */
  | "show"
  | "sign"
  /** What is wrong with its account is put right on the screen of the accounts. */
  | "account"
  | "create"
  | "folder"
  | "install-stop"
  | "starter";

export type Client = {
  name: string;
  /** Whether it has a folder. The hotkey of a client without one cannot be set. */
  made: boolean;
  /** Whether its game is running. */
  live: boolean;
  account: number | null;
  /** The line over the account: 로그인 완료, 실행 시 자동 로그인. `null` with no account. */
  login: Word | null;
  /** Whether its start waits for an OTP: the field for one is where the button was. */
  otp: boolean;
  /** Why another account cannot be chosen. */
  accountOff: Off;
  path: string;
  /** What the path is of: 본클 폴더, 선택한 폴더. */
  pathName: string;
  status: Word;
  /** The line along its upper edge. */
  stripe: "" | "opening" | "waiting" | "failed" | "live";
  /** A word on the state, under the path. `tip` is what it says in full. */
  reason: { text: string; tone: "muted" | "warn" | "bad"; tip: string } | null;
  action: { does: ClientAct; label: string; off: Off };
};

export type FootAct =
  | "run-all"
  | "stop-all"
  | "add-account"
  | "patch"
  | "patch-pause"
  | "recover"
  | "check"
  | "scan-cancel"
  | "install-open"
  | "install-pause"
  | "create-cancel"
  | "create"
  | "install"
  | "none";

export type Foot = {
  title: string;
  /** "rate" is a percentage and "count" a number of clients, drawn as large figures. */
  look: "word" | "rate" | "count";
  tone: "" | "good" | "warn" | "bad";
  note: string;
  /** What the note says in full. "" where it says it all. */
  tip: string;
  /** How far the line over the band is drawn. */
  percent: number;
  /** Whether that line is drawn as one that stopped. */
  failed: boolean;
  /** How much of a download is there and how much there is to it. `done` is "" before it. */
  size: { done: string; total: string } | null;
  action: { does: FootAct; label: string; off: Off };
};

/** One line of what is looked at before a folder is used. */
export type Check = { text: string; bad: boolean };

/** The folder of the same name that is there already. */
export type Found = Check & {
  /** Whether it can be deleted from here. */
  removable: boolean;
  deleting: boolean;
};

export type CreateView = {
  slot: Slot;
  /** Whether the client has a folder and is to have another one. */
  changing: boolean;
  path: string;
  /** What is wrong with the folder itself: "쓰기 권한 없음". */
  pathError: string;
  /** 용량 절약 or 전체 복사. */
  method: "link" | "copy";
  methodOff: Off;
  drive: Check;
  space: Check;
  found: Found;
  /** Why nothing on this screen can be changed now. */
  off: Off;
  foot: Foot;
};

export type InstallView = {
  path: string;
  pathError: string;
  drive: Check;
  space: Check;
  found: Found;
  off: Off;
  foot: Foot;
};

/** The folder of a client in the settings. */
export type FolderRow = {
  path: string;
  error: string;
  /** Whether the button makes the client, as it has no folder yet. */
  makes: boolean;
  off: Off;
};

/** What a settings code brings, for the user to look through before it replaces theirs. */
export type CodeReview = {
  /** "2027-01-08까지", "무기한". */
  until: string;
  accounts: number;
  passwords: number;
  presets: number;
  links: number;
  keys: number;
  /** The clients the mouse is kept in: "본클, 3클". */
  targets: string;
  /** The links that lead somewhere else than the game's homepage. */
  outside: { name: string; host: string; url: string }[];
};

/** Why a settings code was not taken: which field it is about, and what is wrong with it. */
export type CodeError = { field: "code" | "pass"; text: string };

/**
 * What the window of the homepage shows above the homepage itself: a tab for each account,
 * which has a browser of its own, and the buttons for the page that is open. The homepage is
 * no part of this page, and what is typed there never passes through it.
 */
export type SiteView = {
  /** As in `Snapshot`. */
  revision: number;
  theme: Theme;
  tabs: SiteTab[];
  /** The tab that is open. */
  open: number;
  links: Link[];
  canBack: boolean;
  loading: boolean;
  /** Whether every account shows the page that is open here. */
  same: boolean;
};

export type SiteTab = {
  /** The account, or 0 where there is none and the homepage is shown logged out. */
  id: number;
  name: string;
  /** The page it shows, or how its login stands: 로그인 중, 로그인 필요, OTP 입력 필요. */
  note: string;
  state: "page" | "pending" | "waiting";
};
