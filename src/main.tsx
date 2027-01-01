import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { flushSync } from "react-dom";
import { backend, inApp } from "./tauri";
import { Button, State, Tooltip, focus, trap, useColor } from "./ui";
import { Session, Confirmations, rememberPlaces, deferChanges } from "./session";
import { Clients } from "./Clients";
import { Folders } from "./Folders";
import { Accounts } from "./Accounts";
import { Settings } from "./Settings";
import { Extras } from "./Extras";
import { CodeDialog } from "./CodeDialog";
import type { Snapshot, Slot } from "./types";
import { useMotion } from "./motion";
import "./app.css";

const preview =
  !inApp && (import.meta.env.DEV || import.meta.env.MODE === "standins")
    ? await import("./standins/backend")
    : null;
const api = preview?.api ?? backend;
const icons = ["monitor", "user", "sliders", "cog"] as const;
function FirstPc() {
  return (
    <section
      role="dialog"
      className="popup pc-prompt"
      aria-label="PC 사용 환경 선택"
      aria-modal="true"
      onKeyDown={trap}
    >
      <h2>PC 사용 환경 선택</h2>
      <div className="pc-choices">
        <Button
          cmd="personal"
          className="choice-large"
          size="large"
          icon="home"
          aria-label="내 PC"
          aria-description="앱 종료 후에도 로그인 유지"
          onClick={() => api.setPc("home")}
        >
          <span className="choice-name">내 PC</span>
          <span className="choice-help" aria-hidden="true">
            앱 종료 후에도 <br />
            로그인 유지
          </span>
        </Button>
        <Button
          cmd="public"
          className="choice-large"
          size="large"
          icon="cafe"
          tone="neutral"
          autoFocus
          aria-label="PC방"
          aria-description="앱 종료 시 로그아웃 및 입력한 정보 삭제"
          onClick={() => api.setPc("cafe")}
        >
          <span className="choice-name">PC방</span>
          <span className="choice-help" aria-hidden="true">
            앱 종료 시 로그아웃 및 <br />
            입력한 정보 삭제
          </span>
        </Button>
      </div>
    </section>
  );
}
function App({ s }: { s: Snapshot }) {
  const [page, set] = useState(preview?.page() ?? 0),
    [adding, add] = useState<Slot | null>(null),
    [dialog, setDialog] = useState("");
  useMotion(s, page);
  const lastDialog = useRef(dialog);
  useLayoutEffect(() => {
    if (lastDialog.current && !dialog) focus('[data-do="code-' + lastDialog.current + '"]');
    lastDialog.current = dialog;
  }, [dialog]);
  const color = useColor(s.settings.theme),
    first = !s.pc,
    blocked = first || !!dialog,
    cafe = s.pc === "cafe";
  function go(to: number, slot?: Slot) {
    set(to);
    add(slot ?? null);
    preview?.navigate(to);
    if (page !== to || s.create || s.install) void api.leave();
  }
  useLayoutEffect(() => {
    if (preview && preview.page() !== page) set(preview.page());
  }, [s.revision, page]);
  const prev = useRef(s);
  useLayoutEffect(() => {
    const was = prev.current;
    prev.current = s;
    if (page !== 0 || document.activeElement?.matches("nav button")) return;
    if ((was.create && !s.create) || (was.install && !s.install)) {
      const slot = was.create?.slot ?? 0;
      const card = document.querySelector<HTMLElement>('article[data-slot="' + slot + '"]');
      if (was.install && !s.clients[0].made) focus(".act:enabled");
      else
        (
          card?.querySelector<HTMLElement>(s.clients[slot].made ? ".select:enabled" : ".action:enabled") ||
          card?.querySelector<HTMLElement>(".select:enabled") ||
          card
        )?.focus();
    }
  }, [s, page]);
  const content =
    page === 1 ? (
      <Accounts />
    ) : page === 2 ? (
      <Extras />
    ) : page === 3 ? (
      <Settings />
    ) : s.create || s.install ? (
      <Folders />
    ) : (
      <Clients />
    );
  return (
    <Session.Provider value={{ api, s, page, go, adding, dialog, setDialog }}>
      <div
        className="app"
        id="app"
        data-color={color}
        onKeyDown={(e) => {
          if (e.key === "Escape" && !blocked && page === 0 && (s.create || s.install)) void api.leave();
        }}
      >
        <Confirmations>
          <header inert={blocked} className="top" data-tauri-drag-region="">
            {cafe && <State text="PC방" icon="cafe" tone="warn" />}
            <b className="logo">GERSANG MULTI</b>
            <div className="tools">
              <Button
                cmd="min"
                tone="quiet"
                className="icon-only window-btn"
                icon="dash"
                aria-label="앱 창 최소화"
                onClick={() => api.minimize()}
              />
              <Button
                cmd="close"
                tone="danger"
                className="icon-only window-btn"
                icon="x"
                aria-label={cafe ? "앱 종료" : "앱 창 닫기"}
                onClick={() => api.close()}
              />
            </div>
          </header>
          <nav inert={blocked}>
            {!first &&
              ["클라", "계정", "부가기능", "설정"].map((name, i) => (
                <Button
                  key={i}
                  cmd={"page:" + i}
                  icon={icons[i]}
                  className="nav-item"
                  tone="quiet"
                  aria-current={i === page ? "page" : undefined}
                  onClick={() => go(i)}
                >
                  {((i === 0 && s.mark) || (i === 3 && s.app.update && s.settings.notify)) && (
                    <i className={"mark " + (i === 0 ? s.mark : "")} />
                  )}
                  {name}
                </Button>
              ))}
          </nav>
          <main inert={blocked}>{!first && content}</main>
          {first ? <FirstPc /> : dialog ? <CodeDialog /> : null}
          <Tooltip />
        </Confirmations>
      </div>
    </Session.Provider>
  );
}

const root = createRoot(document.getElementById("root")!);
let drawn = false,
  manual = false;
// Only defer a changed action after an unsolicited snapshot.
document.addEventListener(
  "click",
  (e) => {
    manual = !!(e.target as Element).closest(
      'button:enabled:is(.act,.action,[data-do="erase-folder"],[data-do="install"],[data-do="run"])',
    );
  },
  true,
);
function Root() {
  const [snapshot, show] = useState<Snapshot>();
  useEffect(
    () =>
      api.watch((s) => {
        const old = rememberPlaces(),
          before = document.activeElement as HTMLElement | null,
          card = before?.closest<HTMLElement>("article");
        const direct = preview ? preview.direct() : manual;
        manual = false;
        const draw = () => {
          flushSync(() => show(s));
          if (!direct) deferChanges(old);
          if (before?.matches("button:disabled") && before === document.activeElement) before.blur();
          if (
            before &&
            !before.hasAttribute("data-wait") &&
            before !== document.body &&
            document.activeElement === document.body
          ) {
            if (card?.isConnected) card.focus();
            else focus("main h1[tabindex], .stage[tabindex]");
          }
          if (!drawn) {
            drawn = true;
            api.drawn();
          }
        };
        if (!drawn) queueMicrotask(draw);
        else draw();
      }),
    [],
  );
  return snapshot ? <App key={preview?.generation()} s={snapshot} /> : null;
}
// Measure the controls with the bundled font on the very first frame.
await document.fonts.load('500 14px "Pretendard Variable"').catch(() => {});
root.render(<Root />);
