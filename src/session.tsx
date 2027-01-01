import { createContext, useContext, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { Backend } from "./backend";
import type { Snapshot, Slot } from "./types";
import { Button, control, focus } from "./ui";

type View = {
  api: Backend;
  s: Snapshot;
  page: number;
  go: (page: number, slot?: Slot) => void;
  adding: Slot | null;
  dialog: string;
  setDialog: (name: string) => void;
};
export const Session = createContext<View | null>(null);
export const useView = () => useContext(Session)!;
export const slots = [0, 1, 2] as const;

type Confirmation = {
  cmd: string;
  ask: (cmd: string) => void;
  dismiss: (restore?: boolean) => void;
  erase: (fn: () => Promise<void>, name: string) => void;
};
const Pending = createContext<Confirmation | null>(null);
export const useConfirm = () => useContext(Pending)!;

const face = (b: HTMLButtonElement) =>
  [b.dataset.do, b.textContent?.trim(), b.getAttribute("aria-pressed"), b.getAttribute("aria-checked")].join(
    "|",
  );
export function Confirmations({ children }: { children: ReactNode }) {
  const [cmd, ask] = useState(""),
    [message, announce] = useState("");
  const pressed = useRef<string | null>(null);
  function dismiss(restore = true) {
    const inside = document.activeElement?.matches('[data-do^="erase-"],[data-do^="keep-"]');
    ask("");
    if (restore && inside) requestAnimationFrame(() => focus(control(cmd)));
  }
  function erase(fn: () => Promise<void>, name: string) {
    dismiss();
    announce(name + " 중");
    void fn().then(
      () => announce(name + " 완료"),
      () => announce(name + " 실패"),
    );
  }
  useLayoutEffect(() => {
    if (!cmd) return;
    focus('button[data-do^="keep-"]');
    const timeout = setTimeout(() => dismiss(), 5000);
    return () => clearTimeout(timeout);
  }, [cmd]);
  useLayoutEffect(() => {
    function click(e: MouseEvent) {
      const b = (e.target as Element).closest<HTMLButtonElement>("button[data-do]");
      // A second click must never activate a replacement button.
      if (e.detail > 1 && pressed.current !== null && (!b || pressed.current !== face(b))) {
        e.stopPropagation();
        e.preventDefault();
        return;
      }
      if (e.detail <= 1) pressed.current = b ? face(b) : "";
      if (cmd && !b?.dataset.do?.startsWith("erase-")) dismiss(!!b?.dataset.do?.startsWith("keep-"));
    }
    function key(e: KeyboardEvent) {
      if (e.repeat && e.key === "Enter" && (e.target as Element).matches("button,input")) {
        e.stopPropagation();
        e.preventDefault();
      }
      if (cmd && e.key === "Escape") {
        dismiss();
        e.stopPropagation();
        e.preventDefault();
      }
    }
    document.addEventListener("click", click, true);
    document.addEventListener("keydown", key, true);
    return () => {
      document.removeEventListener("click", click, true);
      document.removeEventListener("keydown", key, true);
    };
  }, [cmd]);
  return (
    <Pending.Provider value={{ cmd, ask, dismiss, erase }}>
      {children}
      <span id="operation-status" role="status">
        {message}
      </span>
    </Pending.Provider>
  );
}
export function Remove({
  kind,
  id,
  name,
  off,
  children,
}: {
  kind: "set" | "link" | "account";
  id: number;
  name: string;
  off?: string | null;
  children?: ReactNode;
}) {
  const { api } = useView(),
    confirm = useConfirm();
  const cmd = (kind === "account" ? "delete" : "delete-" + kind) + ":" + id,
    size = kind === "set" ? "small" : "default";
  const label =
    kind === "set"
      ? "프리셋 " + name + " 삭제"
      : name + (kind === "account" ? " 계정 등록 해제" : " 바로가기 삭제");
  if (confirm.cmd !== cmd)
    return (
      <>
        {children}
        <Button
          cmd={cmd}
          size={size}
          className="icon-only trash"
          icon="trash-2"
          aria-label={label}
          tone="danger"
          off={off}
          onClick={() => confirm.ask(cmd)}
        />
      </>
    );
  return (
    <div className="confirm confirm-in" role="group" aria-label={label + " 확인"}>
      <Button
        cmd={"erase-" + kind + ":" + id}
        title={label}
        aria-label={label + " 확정"}
        size={size}
        off={off}
        onClick={() =>
          confirm.erase(
            () =>
              kind === "account"
                ? api.removeAccount(id)
                : kind === "link"
                  ? api.removeLink(id)
                  : api.removePreset(id),
            label,
          )
        }
      >
        {kind === "account" ? (
          "등록 해제"
        ) : kind === "link" ? (
          "삭제"
        ) : (
          <>
            프리셋 <span className="clip">{name}</span> 삭제
          </>
        )}
      </Button>
      <Button size={size} cmd={"keep-" + kind}>
        취소
      </Button>
    </div>
  );
}

const places = [".act", ...slots.map((i) => 'article[data-slot="' + i + '"] .action.btn')];
// Compare only controls that were active immediately before a backend event.
export function rememberPlaces() {
  return places.map((q) => {
    const b = document.querySelector<HTMLButtonElement>(q);
    return b && !b.disabled ? { key: face(b), focused: b === document.activeElement } : null;
  });
}
export function deferChanges(old: ReturnType<typeof rememberPlaces>) {
  old.forEach((prev, i) => {
    const b = document.querySelector<HTMLButtonElement>(places[i]);
    if (!prev || !b || b.disabled || face(b) === prev.key) return;
    const key = face(b);
    b.disabled = true;
    b.dataset.wait = "true";
    setTimeout(() => {
      if (!b.isConnected || !b.dataset.wait) return;
      delete b.dataset.wait;
      b.disabled = b.hasAttribute("data-off");
      if (face(b) === key && prev.focused && document.activeElement === document.body)
        b.focus({ preventScroll: true });
    }, 600);
  });
}
