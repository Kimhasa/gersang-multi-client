import type { SiteBackend } from "../backend";
import type { SiteView, SiteTab } from "../types";
const options = new URLSearchParams(location.search);
const links = ["거상 홈페이지", "출석 체크", "이벤트"].map((name, i) => ({
  id: i + 1,
  name,
  url: "https://www.gersang.co.kr/" + ["", "attendance", "event"][i],
}));
const names = location.hash === "#browser-empty" ? ["등록된 계정 없음"] : ["본캐", "부캐1", "창고"];
if (location.hash === "#browser-many")
  names.push("부캐2", "부캐3", "창고2", "창고3", "부캐4", "부캐5", "부캐6");
const tabs: SiteTab[] = names.map((name, i) => ({
  id: names.length === 1 ? 0 : i + 1,
  name,
  note:
    i === 1
      ? "OTP 입력 필요"
      : i === 2
        ? "로그인 필요"
        : links[Number(options.get("link") || 2) - 1]?.name || "거상 홈페이지",
  state: i === 1 || i === 2 ? "waiting" : "page",
}));
const view: SiteView = {
  revision: 0,
  theme: options.get("color") === "dark" ? "dark" : "light",
  tabs,
  open: Number(options.get("account")) || tabs[0].id,
  links,
  canBack: false,
  loading: false,
  same: false,
};
const history = new Map<number, string[]>();
let emit: (s: SiteView) => void;
const current = () => tabs.find((t) => t.id === view.open) ?? tabs[0];
function render() {
  view.revision++;
  view.same = tabs.every((t) => t.note === current().note);
  view.canBack = !!history.get(view.open)?.length;
  emit(structuredClone(view));
}
function visit(tab: SiteTab, note: string) {
  history.set(tab.id, [...(history.get(tab.id) ?? []), tab.note]);
  tab.note = note;
  tab.state = "page";
}
export const api: SiteBackend = {
  watch(show) {
    emit = show;
    render();
    return () => {
      emit = () => {};
    };
  },
  fit(height) {
    document.documentElement.dataset.height = String(height);
  },
  async tab(id) {
    view.open = id;
    render();
  },
  async back() {
    const last = history.get(view.open)?.pop();
    if (last) current().note = last;
    render();
  },
  async reload() {
    view.loading = true;
    render();
    setTimeout(() => {
      view.loading = false;
      render();
    }, 500);
  },
  async visit(id) {
    visit(current(), links.find((l) => l.id === id)!.name);
    render();
  },
  async visitAll() {
    for (const t of tabs) if (t !== current()) visit(t, current().note);
    render();
  },
  async external() {},
};
