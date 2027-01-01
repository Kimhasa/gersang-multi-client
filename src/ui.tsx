import { useLayoutEffect, useRef, useState, useEffect, type ComponentProps, type ReactNode } from "react";
import { Icon, kinds, labelIcons, type SymbolName } from "./icons";
import type { Off, Theme } from "./types";

export function useColor(theme: Theme) {
  const [media] = useState(() => matchMedia("(prefers-color-scheme: dark)"));
  const [dark, setDark] = useState(media.matches);
  useEffect(() => {
    const change = () => setDark(media.matches);
    media.addEventListener("change", change);
    return () => media.removeEventListener("change", change);
  }, [media]);
  return theme === "system" ? (dark ? "dark" : "light") : theme;
}
export function focus(selector: string) {
  document.querySelector<HTMLElement>(selector)?.focus({ preventScroll: true });
}
export const control = (cmd: string) => `[data-do="${CSS.escape(cmd)}"]`;
export function after(cmd: string) {
  requestAnimationFrame(() => focus(control(cmd)));
}
/** Presses a button that is about to be there. */
export function press(cmd: string) {
  requestAnimationFrame(() => document.querySelector<HTMLElement>(control(cmd))?.click());
}
type Size = "default" | "small" | "large";
type ButtonProps = ComponentProps<"button"> & {
  cmd: string;
  tone?: string;
  size?: Size;
  off?: Off;
  icon?: SymbolName;
};
export function Button({
  cmd,
  tone,
  size = "default",
  off,
  icon,
  children,
  className = "",
  disabled,
  ...props
}: ButtonProps) {
  const label = typeof children === "string" ? children : "",
    erase = cmd.startsWith("erase-");
  const symbol = icon ?? (erase ? "trash-2" : labelIcons[label]);
  return (
    <button
      type="button"
      className={"btn " + className}
      data-do={cmd}
      data-tone={tone || (erase ? "confirm" : kinds[label] || "action")}
      data-size={size}
      disabled={disabled || off != null}
      data-off={off ?? undefined}
      aria-description={off || undefined}
      {...props}
    >
      {symbol && <Icon name={symbol} />}
      {children}
    </button>
  );
}
export function Press({ children, size = "small", ...props }: ButtonProps) {
  return (
    <Button {...props} size={size}>
      {props["aria-pressed"] && <Icon name="check" />}
      <span className="clip">{children}</span>
    </Button>
  );
}
export function State({
  text,
  icon,
  tone = "muted",
  label,
  tip,
}: {
  text: string;
  icon: SymbolName;
  tone?: string;
  label?: string;
  tip?: string;
}) {
  return (
    <span className={"state " + tone} role={label ? "img" : undefined} aria-label={label} title={tip}>
      <Icon name={icon} />
      {text.length > 10 ? (
        <span className="clip" title={tip ? undefined : text}>
          {text}
        </span>
      ) : (
        text
      )}
    </span>
  );
}
export function Field({
  error = "",
  size = "default",
  children,
  ...props
}: Omit<ComponentProps<"input">, "size"> & { size?: Size; error?: string }) {
  const note = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => {
    const n = note.current;
    if (n && error)
      n.parentElement?.style.setProperty("--pad-error", Math.ceil(n.offsetWidth / 4) * 4 + "px");
  }, [error]);
  return (
    <div className="field" data-size={size}>
      <input autoComplete="off" aria-invalid={!!error} {...props} />
      {children}
      <span ref={note} className="bad" role="alert">
        {error && (
          <>
            <Icon name="triangle-alert" />
            {error}
          </>
        )}
      </span>
    </div>
  );
}
export function Row({
  label,
  children,
  className = "",
}: {
  label: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div className={"row " + className}>
      <span className="pair">{label}</span>
      {children}
    </div>
  );
}
export function Group({ label, children }: { label: string; children: ReactNode }) {
  return (
    <section className="group">
      <h3>{label}</h3>
      {children}
    </section>
  );
}
export function Choice({
  children,
  note,
  fixed,
  ...props
}: ButtonProps & { note?: ReactNode; fixed?: boolean }) {
  return (
    <Button {...props} tone="quiet" className="choice" role="menuitemradio">
      {props["aria-checked"] && <Icon name="check" />}
      <span
        className={"clip" + (fixed ? " fixed" : "")}
        title={
          (props.cmd.startsWith("select:") ? "계정 " : props.cmd.startsWith("assign:") ? "배정 클라 " : "") +
          children
        }
      >
        {children}
      </span>
      {note && <small>{note}</small>}
    </Button>
  );
}
export function Picker({
  cmd,
  label,
  text,
  icon,
  children,
  off,
  empty,
}: {
  cmd: string;
  label: string;
  text: string;
  icon?: SymbolName;
  children: ReactNode;
  off?: Off;
  empty?: boolean;
}) {
  const [open, set] = useState(false),
    root = useRef<HTMLDivElement>(null);
  const show = open && off == null,
    title = label + " " + (empty && icon === "user" ? "선택" : text);
  const close = () => {
    set(false);
    root.current?.querySelector("button")?.focus({ preventScroll: true });
  };
  useLayoutEffect(() => {
    if (!show) {
      set(false);
      return;
    }
    const box = root.current!,
      list = box.querySelector<HTMLElement>(".menu")!,
      b = box.getBoundingClientRect(),
      table = box.closest(".account-list"),
      bounds = (table || document.getElementById("app")!).getBoundingClientRect();
    const below = bounds.bottom - b.bottom,
      above = b.top - bounds.top - (box.closest("table")?.tHead?.offsetHeight || 0);
    const height = Math.min(337, list.scrollHeight + 1),
      up = !!table && height > below && above > below;
    box.classList.toggle("up", up);
    list.style.maxHeight = Math.floor(Math.min(height, up ? above : below)) + "px";
    const selected =
      list.querySelector<HTMLElement>("[aria-checked=true]:enabled") ||
      (list.querySelector("button:enabled") as HTMLElement | null);
    selected?.focus({ preventScroll: true });
    selected?.scrollIntoView({ block: "nearest" });
    const outside = (e: Event) => {
      if (!box.contains(e.target as Node)) set(false);
    };
    document.addEventListener("pointerdown", outside, true);
    return () => {
      box.classList.remove("up");
      document.removeEventListener("pointerdown", outside, true);
    };
  }, [show]);
  return (
    <div
      className="picker"
      ref={root}
      onKeyDown={(e) => {
        if (!show) {
          if (["ArrowDown", "ArrowUp"].includes(e.key)) {
            e.preventDefault();
            set(true);
          }
          return;
        }
        if (e.key === "Escape" || e.key === "Tab") {
          e.stopPropagation();
          close();
          return;
        }
        const items = Array.from(root.current!.querySelectorAll<HTMLButtonElement>(".menu button:enabled"));
        const at = items.indexOf(e.target as HTMLButtonElement),
          i = (
            {
              Home: 0,
              End: items.length - 1,
              ArrowDown: (at + 1) % items.length,
              ArrowUp: (at + items.length - 1) % items.length,
            } as Record<string, number>
          )[e.key];
        if (i != null) {
          e.preventDefault();
          items[i]?.focus();
        }
      }}
    >
      <Button
        cmd={cmd}
        tone="quiet"
        className="select"
        icon={icon}
        off={off}
        title={title}
        aria-label={title}
        aria-haspopup="menu"
        aria-expanded={show}
        size={icon === "user" ? "large" : "default"}
        // The second click of a double one leaves it open.
        onClick={(e) => set(!show || e.detail > 1)}
      >
        <span className={empty ? "clip placeholder" : "clip value"}>{text}</span>
        <Icon name="chevron-down" />
      </Button>
      {show && (
        <div
          className="menu list-in"
          role="menu"
          aria-label={label}
          // Not on the way down: the menu would be gone before its choice has heard of the click.
          onClick={(e) => {
            if ((e.target as Element).closest("button:enabled")) close();
          }}
        >
          {children}
        </div>
      )}
    </div>
  );
}

export function trap(e: React.KeyboardEvent) {
  if (e.key !== "Tab") return;
  const items = Array.from(
    e.currentTarget.querySelectorAll<HTMLElement>('button:enabled,input:enabled,[tabindex="0"]'),
  ).filter((n) => n.tabIndex >= 0);
  const i = items.indexOf(document.activeElement as HTMLElement);
  e.preventDefault();
  items[(i + (e.shiftKey ? -1 : 1) + items.length) % items.length]?.focus();
}

export function Tooltip() {
  const [tip, set] = useState<{ text: string; x: number; y: number } | null>(null);
  useEffect(() => {
    const clear = () => set(null);
    const hover = (e: PointerEvent) => {
      const b = (e.target as Element).closest<HTMLButtonElement>("button:disabled[data-off]");
      if (!b?.dataset.off) {
        clear();
        return;
      }
      const r = b.getBoundingClientRect();
      set({ text: b.dataset.off, x: r.left + r.width / 2, y: r.top < 44 ? r.bottom + 8 : r.top - 40 });
    };
    document.addEventListener("pointerover", hover);
    document.addEventListener("pointerdown", clear);
    document.addEventListener("scroll", clear, true);
    document.addEventListener("pointerout", clear);
    return () => {
      document.removeEventListener("pointerover", hover);
      document.removeEventListener("pointerdown", clear);
      document.removeEventListener("scroll", clear, true);
      document.removeEventListener("pointerout", clear);
    };
  }, []);
  return (
    tip && (
      <span
        className="tip"
        role="tooltip"
        ref={(n) => {
          if (n) n.style.left = Math.min(1392 - n.offsetWidth, Math.max(8, tip.x - n.offsetWidth / 2)) + "px";
        }}
        style={{ top: tip.y }}
      >
        {tip.text}
      </span>
    )
  );
}
