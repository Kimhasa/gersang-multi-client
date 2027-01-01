import { useRef, useState, useLayoutEffect } from "react";
import { useView } from "./session";
import { Button, Field, Press, Group, Row, State, trap, focus } from "./ui";
import type { CodeReview, CodeError } from "./types";
const periods = [1, 7, 30, 0, -1];
function calendarDay(delta = 0) {
  const d = new Date();
  d.setDate(d.getDate() + delta);
  return [
    d.getFullYear(),
    String(d.getMonth() + 1).padStart(2, "0"),
    String(d.getDate()).padStart(2, "0"),
  ].join("-");
}
const untilLabel = (date: string) => (date ? date + "까지" : "무기한");
const lockCriteria = ["8자 이상", "영문", "숫자", "특수문자"];
function conditions(value: string) {
  return [
    Array.from(value).length >= 8,
    /[a-z]/i.test(value),
    /[0-9]/.test(value),
    /[\p{P}\p{S}]/u.test(value),
  ];
}
function generateLock(previous: string) {
  const alphabet = "ABCDEFGHJKMNPQRSTUVWXYZ23456789";
  const random = new Uint8Array(24);
  for (;;) {
    crypto.getRandomValues(random);
    let value = "";
    for (const byte of random) {
      if (byte >= 256 - (256 % alphabet.length)) continue;
      if (value.length === 4 || value.length === 9) value += "-";
      value += alphabet[byte % alphabet.length];
      if (value.length === 14) break;
    }
    if (value.length !== 14 || value === previous || !conditions(value).every(Boolean)) continue;
    return value;
  }
}
function Summary({ data, review }: { data: CodeReview; review: boolean }) {
  return (
    <Group label={review ? "덮어쓸 항목 6개" : "내보낼 항목"}>
      <Row
        label={
          <>
            계정 <span className="secondary">클라 배정 포함</span>
          </>
        }
      >
        <span className="value">{data.accounts}개</span>
      </Row>
      <Row label="비밀번호">
        {data.passwords ? (
          <State text={data.passwords + "개 포함"} icon="triangle-alert" tone="warn" />
        ) : (
          "미포함"
        )}
      </Row>
      <Row label="계정 프리셋">
        <span className="value">{data.presets}개</span>
      </Row>
      <Row label="바로가기">
        <span className="value">{data.links}개</span>
      </Row>
      {data.outside.map((l, i) => (
        <Row
          key={i}
          className="outside-link"
          label={<State text="거상 외 주소" icon="triangle-alert" tone="warn" />}
        >
          <div className="pair">
            <bdi className="clip" title={l.name}>
              {l.name}
            </bdi>
            <bdi dir="ltr" className="clip secondary" title={l.url}>
              {l.host}
            </bdi>
          </div>
        </Row>
      ))}
      <Row label="단축키">
        <span className="value">{data.keys}개</span>
      </Row>
      <Row label="마우스 가두기 적용 대상">
        <span className="value">{data.targets}</span>
      </Row>
    </Group>
  );
}

export function CodeDialog() {
  const { s, api, dialog: mode, setDialog } = useView(),
    exporting = mode === "export",
    title = "설정 " + (exporting ? "내보내기" : "가져오기");
  const [review, setReview] = useState<CodeReview | null>(null);
  const data = review ?? {
    until: "",
    accounts: s.accounts.length,
    passwords: s.accounts.filter((a) => a.saved).length,
    presets: s.presets.length,
    links: s.links.length,
    keys: s.settings.keys.filter(Boolean).length,
    targets:
      s.clients
        .filter((_, i) => s.settings.targets[i])
        .map((c) => c.name)
        .join(", ") || "미지정",
    outside: [],
  };
  const [period, setPeriod] = useState(7),
    [custom, change] = useState(""),
    days = period < 0 ? Number(custom) : period;
  const invalid = period < 0 && !(days >= 1 && days <= 365);
  const [visible, reveal] = useState(false),
    [busy, lock] = useState(false);
  const [problem, report] = useState<CodeError | null>(null);
  const code = useRef<HTMLInputElement>(null),
    pass = useRef<HTMLInputElement>(null),
    repeat = useRef<HTMLInputElement>(null);
  const [flags, check] = useState(conditions("")),
    [match, confirm] = useState(""),
    [filled, enable] = useState(false);
  const sending = useRef(false);
  // Keep the secrets in the fields, never in a snapshot or render state.
  function validate() {
    report(null);
    const a = pass.current?.value || "",
      b = repeat.current?.value;
    check(conditions(a));
    confirm(!b ? "설정 코드 암호 확인 필요" : a === b ? "" : "암호 불일치");
    enable(!!a && !!code.current?.value.trim());
  }
  const off =
    problem?.text ||
    (exporting
      ? invalid
        ? "유효 기간 1~365일 입력 필요"
        : !flags.every(Boolean)
          ? "암호 조건 충족 필요"
          : match
      : filled
        ? ""
        : "설정 코드와 암호 입력 필요");
  function clear() {
    for (const ref of [code, pass, repeat]) if (ref.current) ref.current.value = "";
  }
  function close(success = false) {
    clear();
    if (!success && !exporting) void api.dropCode();
    if (success) window.dispatchEvent(new Event("done-" + mode));
    setDialog("");
  }
  function pick(next: number) {
    if (next !== period) change(next < 0 && period ? String(period) : "");
    setPeriod(next);
    requestAnimationFrame(() => {
      if (next < 0) document.querySelector<HTMLInputElement>(".expiry-days")?.select();
      else focus(".periods [aria-pressed=true]");
    });
  }
  useLayoutEffect(() => {
    if (review) {
      const box = document.querySelector<HTMLElement>(".code-review")!;
      if (box.scrollHeight <= box.clientHeight) box.removeAttribute("tabindex");
      focus('[data-do="code-cancel"]');
    } else if (!busy)
      (problem?.field === "code" ? code : problem ? pass : exporting ? pass : code).current?.focus();
  }, [review, busy]);
  async function submit() {
    if (sending.current || (!review && off)) return;
    sending.current = true;
    lock(true);
    focus(".code-dialog");
    try {
      if (review) {
        await api.applyCode();
        close(true);
        return;
      }
      if (exporting) {
        const result = await api.exportCode(pass.current!.value, days || null);
        if (result.ok) close(true);
        else report({ field: "pass", text: result.problem });
      } else {
        const result = await api.readCode(code.current!.value.trim(), pass.current!.value);
        if (result.ok) {
          clear();
          setReview(result.review);
        } else report(result.problem);
      }
    } catch {
      report({ field: "pass", text: exporting ? "설정 코드 생성 실패" : "코드 확인 실패" });
    } finally {
      sending.current = false;
      lock(false);
    }
  }
  function lockRow(again: boolean) {
    const label = "설정 코드 암호" + (again ? " 확인" : "");
    const issue = again
      ? flags.every(Boolean) && match === "암호 불일치"
        ? match
        : ""
      : problem?.field === "pass"
        ? problem.text
        : "";
    const input = (
      <Field
        disabled={busy}
        ref={again ? repeat : pass}
        className="code-lock plain"
        type={visible ? "text" : "password"}
        spellCheck={false}
        autoCapitalize="off"
        autoComplete="new-password"
        data-lock={again ? 1 : 0}
        placeholder={label}
        aria-label={label}
        onInput={validate}
        error={issue}
      />
    );
    return (
      <Row label={label}>
        {exporting ? (
          <div className="pair pathbox lock-entry">
            {input}
            {again ? (
              <Button
                cmd="code-reveal"
                disabled={busy}
                className="key-edit"
                tone="neutral"
                icon={visible ? "eye-off" : "eye"}
                onClick={() => reveal(!visible)}
              >
                {visible ? "암호 숨기기" : "암호 표시"}
              </Button>
            ) : (
              <Button
                cmd="code-generate"
                disabled={busy}
                className="key-edit"
                onClick={() => {
                  pass.current!.value = repeat.current!.value = generateLock(pass.current!.value);
                  reveal(true);
                  validate();
                }}
              >
                암호 자동 생성
              </Button>
            )}
          </div>
        ) : (
          input
        )}
      </Row>
    );
  }
  return (
    <section
      className="popup code-dialog"
      role="dialog"
      tabIndex={-1}
      aria-label={title}
      aria-modal="true"
      onKeyDown={(e) => {
        trap(e);
        if (busy) return;
        if (e.key === "Escape") {
          e.stopPropagation();
          close();
        }
        if (e.key === "Enter" && e.target instanceof HTMLInputElement && !e.nativeEvent.isComposing) {
          if (off && exporting) repeat.current?.focus();
          else void submit();
        }
        if (
          (e.target as Element).matches(".period-option,.expiry-days") &&
          ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(e.key)
        ) {
          e.preventDefault();
          pick(periods[(periods.indexOf(period) + (["ArrowLeft", "ArrowUp"].includes(e.key) ? 4 : 1)) % 5]);
        }
      }}
    >
      <div className="pair review-title">
        <h2>{title}</h2>
        {review && (
          <div className="pair">
            <span className="label">유효 기간</span>
            <span className="value">{review.until}</span>
          </div>
        )}
      </div>
      {review ? (
        <>
          <div className="code-review" tabIndex={0} role="region" aria-label="덮어쓸 항목과 유지할 설정">
            <Summary data={review} review />
            <Group label="이 PC에서 유지">
              <Row label="게임">게임 폴더, 클라 폴더, 게임 창 위치</Row>
              <Row label="앱">앱 테마, 스위치, PC 사용 환경</Row>
            </Group>
          </div>
          {s.pc === "cafe" && !!review.passwords && (
            <State text="앱 종료 시 가져온 비밀번호 삭제" icon="triangle-alert" tone="warn" />
          )}
        </>
      ) : exporting ? (
        <>
          <Summary data={data} review={false} />
          <div>
            <section className="group">
              <h3>
                <span className="pair">
                  유효 기간
                  <span className="secondary period-date" aria-live="polite">
                    {days && !invalid ? untilLabel(calendarDay(days)) : ""}
                  </span>
                </span>
              </h3>
              <div className="pair">
                <div className="pair periods" role="group" aria-label="설정 코드 유효 기간">
                  {periods.map((n) => (
                    <Press
                      key={n}
                      cmd={"period:" + n}
                      className="period-option"
                      size="default"
                      aria-pressed={period === n}
                      disabled={busy}
                      tabIndex={period === n ? 0 : -1}
                      onClick={() => pick(n)}
                    >
                      {n < 0 ? "직접 입력" : n ? n + "일" : "무기한"}
                    </Press>
                  ))}
                </div>
                <Field
                  aria-label="설정 코드 유효 기간 일수"
                  className="expiry-days plain"
                  placeholder="1~365"
                  inputMode="numeric"
                  disabled={period !== -1 || busy}
                  value={custom}
                  onChange={(e) => change(e.target.value.replace(/\D/g, ""))}
                  error={invalid && custom ? "1~365일" : ""}
                />
                <span>일</span>
              </div>
            </section>
            <div className="lock-fields">
              {lockRow(false)}
              <div
                className="pair requirements"
                role="group"
                aria-label="설정 코드 암호 조건"
                aria-live="polite"
              >
                {flags.map((ok, i) => (
                  <State
                    key={i}
                    text={lockCriteria[i]}
                    icon={ok ? "check" : "circle"}
                    tone={ok ? "good" : "muted"}
                    label={lockCriteria[i] + (ok ? " 충족" : " 미충족")}
                  />
                ))}
              </div>
              {lockRow(true)}
            </div>
          </div>
        </>
      ) : (
        <div>
          <Row label="설정 코드">
            <div className="pair pathbox">
              <Field
                disabled={busy}
                ref={code}
                className="code-text plain"
                aria-label="설정 코드"
                spellCheck={false}
                placeholder="설정 코드"
                onInput={validate}
                error={problem?.field === "code" ? problem.text : ""}
              />
              <Button
                cmd="code-paste"
                disabled={busy}
                aria-label="설정 코드 붙여넣기"
                onClick={async () => {
                  const text = await api.pasteCode();
                  if (code.current && !sending.current) {
                    code.current.value = text.trim();
                    code.current.setSelectionRange(0, 0);
                    validate();
                    pass.current?.focus();
                  }
                }}
              >
                붙여넣기
              </Button>
            </div>
          </Row>
          {lockRow(false)}
        </div>
      )}
      <div className="pair code-actions">
        {review ? (
          <Button cmd="code-apply" tone="confirm" disabled={busy} onClick={submit}>
            6개 항목 덮어쓰기
          </Button>
        ) : (
          <Button
            cmd="code-submit"
            className="code-main"
            icon={busy ? "loader" : undefined}
            aria-busy={busy || undefined}
            off={busy ? (exporting ? "설정 코드 생성 중" : "코드 확인 중") : off || null}
            onClick={submit}
          >
            {busy
              ? exporting
                ? "설정 코드 생성 중"
                : "코드 확인 중"
              : exporting
                ? "설정 코드 복사"
                : "코드 확인"}
          </Button>
        )}
        <Button cmd="code-cancel" disabled={busy} onClick={() => close()}>
          취소
        </Button>
      </div>
    </section>
  );
}
