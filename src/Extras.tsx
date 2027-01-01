import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Toggle } from "./Settings";
import { useView, slots } from "./session";
import { Button, Field, Row, Group, Press, after } from "./ui";
import type { Each } from "./types";

const names = [
  "마우스 가두기 켜기/끄기",
  "키를 누르는 동안 마우스 가두기 해제",
  "본클 창 전환",
  "2클 창 전환",
  "3클 창 전환",
  "게임 창 순차 전환",
];
const labels = ["가두기 켜기/끄기", "누르는 동안 해제", "본클", "2클", "3클", "순차 전환"];
const modifiers: Record<string, string> = { Control: "Ctrl", Shift: "Shift", Alt: "Alt", Meta: "Win" };
function modifier(code: string) {
  return modifiers[code.replace(/(Left|Right)$/, "")];
}
const keyNames: Record<string, string> = {
  Space: "Space",
  Enter: "Enter",
  NumpadEnter: "Enter",
  Pause: "Pause",
  PageUp: "Page Up",
  PageDown: "Page Down",
  End: "End",
  Home: "Home",
  ArrowLeft: "Left",
  ArrowRight: "Right",
  ArrowUp: "Up",
  ArrowDown: "Down",
  Insert: "Insert",
  Delete: "Delete",
  ScrollLock: "Scroll Lock",
  PrintScreen: "Print Screen",
  NumLock: "Num Lock",
  NumpadMultiply: "Num *",
  NumpadAdd: "Num +",
  NumpadSubtract: "Num -",
  NumpadDecimal: "Num .",
  NumpadDivide: "Num /",
  Semicolon: ";",
  Equal: "=",
  Comma: ",",
  Minus: "-",
  Period: ".",
  Slash: "/",
  Backquote: "`",
  BracketLeft: "[",
  Backslash: "\\",
  BracketRight: "]",
  Quote: "'",
};
// Physical keys keep the same names while an IME is composing.
function keyName(code: string) {
  if (/^(Key[A-Z]|Digit\d)$/.test(code)) return code.slice(-1);
  if (/^F([1-9]|1\d|2[0-4])$/.test(code)) return code;
  if (/^Numpad\d$/.test(code)) return "Num " + code.slice(-1);
  return keyNames[code];
}
function Hotkey({ index: i }: { index: number }) {
  const { api, s } = useView(),
    [active, set] = useState(false),
    [error, err] = useState("");
  const field = useRef<HTMLInputElement>(null),
    chord = useRef(false),
    pending = useRef(false);
  const off = i > 1 && i < 5 && !s.clients[i - 2].made,
    label = names[i] + " 단축키";
  useLayoutEffect(() => {
    if (active) {
      field.current?.focus();
      chord.current = false;
    }
  }, [active]);
  useEffect(() => {
    if (active) {
      void api.choosingKey(true);
      return () => {
        void api.choosingKey(false);
      };
    }
  }, [active, api]);
  function cancel(restore = true) {
    set(false);
    err("");
    if (restore) after("hotkey:" + i);
  }
  async function save(combo: string) {
    if (pending.current) return;
    pending.current = true;
    const result = await api.setKey(i, combo);
    pending.current = false;
    if (document.activeElement !== field.current) return;
    if (!result.ok) {
      err(result.problem);
      return;
    }
    cancel();
  }
  return (
    <Row
      className={off ? "disabled" : ""}
      label={
        <>
          {labels[i]}
          {off && <small className="secondary">생성 전</small>}
        </>
      }
    >
      <div className="pair pathbox">
        <Field
          className="key plain"
          ref={field}
          data-key={i}
          tabIndex={-1}
          readOnly
          disabled={off}
          value={active ? "단축키 입력" : s.settings.keys[i] || "미지정"}
          aria-label={label}
          error={error}
          onMouseDown={(e) => {
            if (!active) e.preventDefault();
          }}
          onBlur={(e) => {
            if (active && !(e.relatedTarget as HTMLElement)?.matches('[data-do="hotkey:' + i + '"]'))
              cancel(false);
          }}
          onKeyDown={(e) => {
            if (!active) return;
            if (e.code === "Tab") {
              cancel(false);
              return;
            }
            e.preventDefault();
            e.stopPropagation();
            if (e.repeat) return;
            if (e.code === "Escape") return cancel();
            if (e.code === "Backspace") return void save("");
            if (modifier(e.code)) {
              chord.current =
                (e.ctrlKey && e.altKey) ||
                (e.shiftKey && (e.altKey || e.ctrlKey)) ||
                (e.metaKey && (e.shiftKey || e.ctrlKey || e.altKey));
              return;
            }
            const key = keyName(e.code);
            if (!key) {
              chord.current = true;
              return;
            }
            chord.current = true;
            void save(
              [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Win", key]
                .filter(Boolean)
                .join(" + "),
            );
          }}
          onKeyUp={(e) => {
            if (active && modifier(e.code) && !chord.current) void save(modifier(e.code));
          }}
        />
        <Button
          className="key-edit"
          cmd={"hotkey:" + i}
          aria-label={label + " 변경" + (active ? " 취소" : "")}
          off={off ? "클라 생성 필요" : null}
          onClick={() => (active ? cancel() : set(true))}
        >
          {active ? "취소" : "단축키 변경"}
        </Button>
      </div>
    </Row>
  );
}
export function Extras() {
  const { s, api } = useView(),
    { positions: p } = s;
  return (
    <section className="stage">
      <h1>부가기능</h1>
      <div className="settings">
        <div>
          <Group label="마우스 가두기">
            <Toggle name="lock" label="마우스 가두기" />
            <Row label="적용 대상">
              <div className="pair">
                {slots.map((i) => (
                  <Press
                    key={i}
                    cmd={"target:" + i}
                    aria-pressed={s.settings.targets[i]}
                    onClick={() => {
                      const targets: Each<boolean> = [...s.settings.targets];
                      targets[i] = !targets[i];
                      void api.setSettings({ targets });
                    }}
                  >
                    {s.clients[i].name}
                  </Press>
                ))}
              </div>
            </Row>
            <Hotkey index={0} />
            <Hotkey index={1} />
          </Group>
          <Group label="창 전환">
            {[2, 3, 4, 5].map((i) => (
              <Hotkey key={i} index={i} />
            ))}
          </Group>
        </div>
        <div>
          <Group label="게임 창 위치">
            <Toggle name="move" label="클라 실행 시 위치 복원" />
            {slots.map((i) => (
              <Row key={i} label={s.clients[i].name}>
                <span className="value">{p.of[i] || "미저장"}</span>
              </Row>
            ))}
            <Row label={p.save && <span className="secondary">{p.save}</span>}>
              <div className="pair">
                <Button cmd="save-positions" off={p.save} onClick={() => api.savePositions()}>
                  현재 위치 저장
                </Button>
                <Button
                  cmd="restore-positions"
                  tone="neutral"
                  off={p.restore}
                  onClick={() => api.restorePositions()}
                >
                  위치 복원
                </Button>
              </div>
            </Row>
          </Group>
        </div>
      </div>
    </section>
  );
}
