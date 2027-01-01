import { useRef, useState, useLayoutEffect } from "react";
import { Icon } from "./icons";
import { useView, Remove, slots } from "./session";
import { State, Button, Field, Choice, Picker, Press, after, press } from "./ui";
import { Band, ShortPath } from "./Folders";
import type { Account, Slot } from "./types";

export function Globe({ a, large = false, off }: { a?: Account; large?: boolean; off?: string | null }) {
  const { api } = useView(),
    title = a ? a.name + " 홈페이지 열기" : "계정 선택 필요";
  return (
    <Button
      cmd={"site:" + (a?.id || 0)}
      tone="quiet"
      className="icon-only"
      size={large ? "large" : "default"}
      icon="globe"
      aria-label={title}
      title={title}
      off={off ?? (a ? null : title)}
      onClick={() => api.openSite({ account: a?.id })}
    />
  );
}
export function Otp({ a, large = false }: { a: Account; large?: boolean }) {
  const { api } = useView(),
    ref = useRef<HTMLInputElement>(null),
    size = large ? "large" : "default";
  useLayoutEffect(() => {
    // Whoever types somewhere else goes on there.
    if (!document.activeElement?.matches("input")) ref.current?.focus();
  }, []);
  function submit() {
    const input = ref.current!;
    void api.sendOtp(a.id, input.value);
    input.value = "";
    input.focus();
  }
  return (
    <div className={"pair otp-bar" + (large ? " action" : "")}>
      <Field
        ref={ref}
        size={size}
        className="otp"
        inputMode="numeric"
        maxLength={8}
        placeholder="OTP 입력"
        aria-label="OTP 입력"
        error={a.otpError}
        onInput={(e) => {
          e.currentTarget.value = e.currentTarget.value.replace(/\D/g, "");
        }}
        onPaste={(e) => {
          const digits = e.clipboardData.getData("text").trim();
          if (/^\d{8}$/.test(digits)) {
            e.preventDefault();
            e.currentTarget.value = digits;
            submit();
          }
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            void api.cancelOtp(a.id).then(() => after(large ? "run:" + a.slot : "login:" + a.id));
          }
          if (e.key === "Enter") submit();
        }}
      />
      <Button cmd="verify" size={size} onClick={submit}>
        인증
      </Button>
    </div>
  );
}
function Card({ slot }: { slot: Slot }) {
  const { api, s, go } = useView(),
    c = s.clients[slot],
    a = s.accounts.find((v) => v.id === c.account);
  const {
    path,
    name,
    reason,
    action: { does, label, off },
  } = c;
  return (
    <article data-slot={slot} className={c.stripe} tabIndex={-1}>
      <div className="split">
        <h2>{name}</h2>
        <State {...c.status} />
      </div>
      <p className="path" title={c.pathName + " " + (path || "미지정")}>
        <Icon name="folder" />
        {path.length > 18 ? (
          <ShortPath path={path} />
        ) : (
          <span className="clip">{path || (slot ? "클라 폴더 없음" : "게임 폴더 없음")}</span>
        )}
      </p>
      {reason && (
        <p className={"reason " + reason.tone} title={reason.tip || undefined}>
          {reason.text}
        </p>
      )}
      <div className="split login-line">
        <span className="muted">계정</span>
        {c.login && <State {...c.login} />}
      </div>
      <div className="pair account-bar">
        <Picker
          label={name + " 계정"}
          text={a?.name || "계정 선택"}
          empty={!a}
          cmd={"menu:" + slot}
          icon="user"
          off={c.accountOff}
        >
          {a && (
            <Choice cmd="unselect" aria-checked={false} onClick={() => api.assign(slot, null)}>
              계정 배정 해제
            </Choice>
          )}
          {s.accounts.map((item) => {
            const owner = item.slot != null && item.slot !== slot ? s.clients[item.slot] : null,
              other = item.busy ? owner : null;
            return (
              <Choice
                key={item.id}
                cmd={"select:" + item.id}
                aria-checked={item.id === a?.id}
                note={
                  other ? (
                    other.name + " 사용 중"
                  ) : (
                    <>
                      {owner && <span className="owner">{owner.name}</span>}
                      <State {...item.word} />
                    </>
                  )
                }
                off={other ? other.name + "에서 계정 사용 중" : null}
                onClick={() => api.assign(slot, item.id)}
              >
                {item.name}
              </Choice>
            );
          })}
          <Button cmd="add-here" className="add" role="menuitem" onClick={() => go(1, slot)}>
            계정 등록
          </Button>
        </Picker>
        <Globe a={a} large off={c.accountOff === "상태 확인 중" ? c.accountOff : null} />
      </div>
      {c.otp && a ? (
        <Otp a={a} large />
      ) : (
        <Button
          cmd={does + ":" + slot}
          aria-label={name + " " + label}
          className="action"
          size="large"
          tone={does === "folder" || does === "install-stop" || does === "show" ? "neutral" : undefined}
          off={off}
          onClick={() => {
            if (does !== "account") return api.client(slot, does);
            go(1);
            press("secret:" + a?.id);
          }}
        >
          {label}
        </Button>
      )}
    </article>
  );
}
function Presets() {
  const { s, api } = useView(),
    { presets, presetsOff: off } = s;
  const active = presets.find((t) => t.id === s.preset);
  const [editing, setEditing] = useState<number | null>(null),
    [error, err] = useState("");
  const field = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    field.current?.select();
  }, [editing, active?.id]);
  if (!active || (s.accounts.length <= 3 && presets.length <= 1)) return null;
  const rename = () => {
    err("");
    setEditing(active.id);
  };
  function save(cancel: boolean, restore: boolean) {
    const name = field.current?.value.trim();
    if (!active) return;
    if (!cancel && name && name !== active.name) {
      if (presets.some((t) => t.name === name)) {
        err("이름 중복");
        return;
      }
      void api.renamePreset(active.id, name);
    }
    setEditing(null);
    err("");
    if (restore) after("set:" + active.id);
  }
  return (
    <div className="pair sets">
      <span className="label">계정 프리셋</span>
      {presets.map((t) =>
        editing === t.id ? (
          <Field
            key={t.id}
            autoFocus
            ref={field}
            size="small"
            maxLength={18}
            defaultValue={t.name}
            error={error}
            aria-label="계정 프리셋 이름"
            className="set-name"
            onBlur={() => save(false, false)}
            onInput={() => err("")}
            onKeyDown={(e) => {
              if (["Enter", "Escape"].includes(e.key) && !e.nativeEvent.isComposing) {
                e.stopPropagation();
                save(e.key === "Escape", true);
              }
            }}
          />
        ) : (
          <Press
            key={t.id}
            cmd={"set:" + t.id}
            className="set-button"
            aria-pressed={active.id === t.id}
            off={off}
            title={"계정 프리셋 " + t.name}
            aria-keyshortcuts="F2"
            onClick={() => api.usePreset(t.id)}
            onDoubleClick={() => {
              if (t.id === active.id) rename();
            }}
            onKeyDown={(e) => {
              if (e.key === "F2" && t.id === active.id) rename();
            }}
          >
            {t.name}
          </Press>
        ),
      )}
      <Button
        cmd="set-add"
        tone="quiet"
        icon="plus"
        size="small"
        className="icon-only"
        off={presets.length >= 4 ? "계정 프리셋 최대 4개" : off}
        aria-label="계정 프리셋 추가"
        onClick={async () => setEditing(await api.addPreset())}
      />
      <Button
        cmd="set-rename"
        tone="quiet"
        icon="pencil"
        size="small"
        className="icon-only"
        off={off}
        title="계정 프리셋 이름 변경"
        aria-label="계정 프리셋 이름 변경"
        onClick={rename}
      />
      <div className="set-actions">
        <Remove
          kind="set"
          id={active.id}
          name={active.name}
          off={presets.length === 1 ? "계정 프리셋 최소 1개 필요" : off}
        />
      </div>
      {off && <span className="secondary">{off}</span>}
    </div>
  );
}
function News() {
  const {
      api,
      s: { news },
    } = useView(),
    [events, set] = useState(false),
    items = events ? news.events : news.notices,
    kind = events ? "이벤트" : "공지사항";
  return (
    <section className="news" aria-label="거상 공지사항 및 이벤트">
      <div className="split">
        <div className="pair">
          <Press cmd="news:0" aria-pressed={!events} onClick={() => set(false)}>
            공지사항
          </Press>
          <Press cmd="news:1" aria-pressed={events} onClick={() => set(true)}>
            이벤트
          </Press>
        </div>
        <Button
          cmd="more"
          tone="quiet"
          className="weak"
          size="small"
          onClick={() =>
            api.openSite({
              news: "https://www.gersang.co.kr/news/" + (events ? "event.gs" : "notice.gs?GSbid=1001"),
            })
          }
        >
          더 보기
        </Button>
      </div>
      {items.length ? (
        items.map((item, i) => (
          <Button
            cmd={"notice:" + i}
            key={item.id}
            tone="quiet"
            size="small"
            title={item.title}
            className={"notice" + (events ? " event" : item.fresh ? " new" : "")}
            onClick={() => api.openSite({ news: item.url })}
          >
            <time>{item.date}</time>
            <span className="clip">{item.title}</span>
            {item.due && <span className={"state " + item.dueTone}>{item.due}</span>}
          </Button>
        ))
      ) : (
        <p className="secondary">
          {news.state === "asking" ? "조회 중" : kind + (news.state === "failed" ? " 조회 실패" : " 없음")}
        </p>
      )}
    </section>
  );
}
export function Clients() {
  const { s, api, go } = useView(),
    v = s.versions;
  return (
    <>
      <section className="stage" tabIndex={-1} aria-label="클라">
        <div className="overview">
          <div className="versions">
            <div className="ver">
              본클 게임 버전 <b>{v.main ?? "—"}</b>
            </div>
            <div className="ver">
              최신 게임 버전 <b className={v.latest || v.asking ? "" : "warn"}>{v.latest ?? (v.asking ? "—" : "조회 실패")}</b>
              {((v.latest && v.at) || v.asking) && (
                <span className="at">{v.asking ? "조회 중" : v.at + " 조회"}</span>
              )}
              <Button
                cmd="refresh"
                tone="quiet"
                className={"icon-only" + (v.asking ? " spin" : "")}
                size="small"
                icon="refresh-cw"
                off={v.asking ? "게임 버전 조회 중" : null}
                title="게임 버전 다시 조회"
                aria-label="게임 버전 다시 조회"
                onClick={() => api.askVersion()}
              />
            </div>
            <div className="pair shortcuts">
              {s.links.length ? (
                s.links.map((l) => (
                  <Button
                    key={l.id}
                    cmd={"link:" + l.id}
                    icon="external"
                    title={l.name + "  " + l.url}
                    size="small"
                    tone="neutral"
                    onClick={() => api.openSite({ link: l.id })}
                  >
                    <span className="clip">{l.name}</span>
                  </Button>
                ))
              ) : (
                <Button cmd="go-links" className="weak" size="small" tone="quiet" onClick={() => go(3)}>
                  바로가기 추가
                </Button>
              )}
            </div>
          </div>
          <News />
        </div>
        <Presets />
        <div className="clients">
          {slots.map((slot) => (
            <Card key={slot} slot={slot} />
          ))}
        </div>
      </section>
      <Band foot={s.foot} />
    </>
  );
}
