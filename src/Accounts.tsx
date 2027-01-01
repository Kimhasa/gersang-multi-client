import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Icon } from "./icons";
import { Button, State, Picker, Choice, Field, after, focus } from "./ui";
import { Remove, useView, slots } from "./session";
import { Globe, Otp } from "./Clients";
import type { Account } from "./types";

function nameError(accounts: Account[], name: string, id?: number) {
  if (!name) return "별명 입력 필요";
  return accounts.some((a) => a.id !== id && a.name === name) ? "별명 중복" : "";
}
function urlError(value: string) {
  return /^https?:\/\//i.test(value) && URL.canParse(value) ? "" : "주소 형식 오류";
}
function Table({
  label,
  headers,
  children,
  kind,
}: {
  label: string;
  headers: string[];
  children: ReactNode;
  kind: string;
}) {
  return (
    <table className={"grid " + kind} aria-label={label}>
      <thead>
        <tr>
          {headers.map((h) => (
            <th scope="col" key={h}>
              {h}
            </th>
          ))}
          <th scope="col" aria-label={label + " 관리"} />
        </tr>
      </thead>
      <tbody>{children}</tbody>
    </table>
  );
}
type Part = "name" | "secret" | "identity" | "link" | "url";
function Editable({
  part,
  id,
  value,
  save,
  saved,
}: {
  part: Part;
  id: number;
  value: string;
  save: (value: string) => Promise<void>;
  saved?: boolean;
}) {
  const { s } = useView();
  const [editing, set] = useState(false),
    [error, err] = useState("");
  const field = useRef<HTMLInputElement>(null);
  const secret = part === "secret",
    credential = secret || part === "identity",
    link = part === "link" || part === "url";
  const cmd =
    { name: "rename", secret: "secret", identity: "identity", link: "edit-name", url: "edit-url" }[part] +
    ":" +
    id;
  const label = {
    name: "계정 별명",
    secret: "비밀번호",
    identity: "아이디",
    link: "바로가기 이름",
    url: "바로가기 주소",
  }[part];
  const text = secret ? (saved ? "저장 완료" : "미저장") : value || "미입력";
  function finish(cancel: boolean, restore: boolean) {
    const input = field.current;
    if (!input) return;
    const next = secret ? input.value : input.value.trim();
    if (!cancel) {
      const issue =
        part === "name"
          ? nameError(s.accounts, next, id)
          : part === "url"
            ? urlError(next)
            : part === "link" && !next
              ? "이름 입력 필요"
              : "";
      if (issue) {
        err(issue);
        return;
      }
      if (next !== value) void save(next);
    }
    input.value = "";
    set(false);
    err("");
    if (restore) after(cmd);
  }
  if (editing)
    return (
      <Field
        ref={field}
        autoFocus
        onFocus={(e) => e.target.select()}
        defaultValue={secret ? "" : value}
        type={secret ? "password" : "text"}
        maxLength={secret ? undefined : part === "identity" ? 40 : part === "url" ? 512 : 18}
        className={link ? "plain link-edit" : part === "name" ? "edit-name" : "plain edit-" + part}
        data-edit={credential ? part : undefined}
        data-part={link ? (part === "url" ? "url" : "name") : undefined}
        aria-label={label}
        placeholder={link ? label.slice(5) : credential ? label : undefined}
        error={error}
        onBlur={() => finish(secret, false)}
        onInput={() => err("")}
        onKeyDown={(e) => {
          if (["Enter", "Escape"].includes(e.key) && !e.nativeEvent.isComposing) {
            e.preventDefault();
            finish(e.key === "Escape", true);
          }
        }}
      />
    );
  return (
    <Button
      cmd={cmd}
      className={part === "name" ? "nickname" : "nickname plain"}
      tone="quiet"
      title={label + " " + text}
      aria-label={credential ? label + " " + text : undefined}
      aria-keyshortcuts="F2 Enter"
      onClick={() => set(true)}
      onKeyDown={(e) => {
        if (e.key === "F2") set(true);
      }}
    >
      {secret ? (
        <State text={text} icon={saved ? "check" : "minus"} tone={saved ? "good" : "muted"} />
      ) : (
        <span className="clip">{part === "url" ? text.replace(/^https:\/\//i, "") : text}</span>
      )}
      <Icon name="pencil" />
    </Button>
  );
}
function Assignment({ a }: { a: Account }) {
  const { api, s } = useView(),
    slot = a.slot;
  return (
    <Picker
      cmd={"client-menu:" + a.id}
      text={slot === null ? "미배정" : s.clients[slot].name}
      label={a.name + " 배정 클라"}
      icon="monitor"
      off={a.busy ? "클라 사용 중" : null}
      empty={slot === null}
    >
      {[...slots, null].map((i) => {
        const c = i === null ? null : s.clients[i],
          owner = c && c.account !== a.id && s.accounts.find((b) => b.id === c.account);
        const note =
          c && !c.made ? (
            "생성 전"
          ) : owner ? (
            <>
              <span className="clip" title={"사용 계정 " + owner.name}>
                {owner.name}
              </span>
              <span> 사용 중</span>
            </>
          ) : null;
        return (
          <Choice
            fixed
            key={i ?? -1}
            cmd={"assign:" + (i ?? -1)}
            aria-checked={i === slot}
            note={note}
            off={note ? c?.name + " " + (owner ? owner.name + " 사용 중" : "생성 전") : null}
            onClick={() => api.assign(i, a.id)}
          >
            {c?.name || "미배정"}
          </Choice>
        );
      })}
    </Picker>
  );
}
function AccountRow({ a }: { a: Account }) {
  const { api, s } = useView();
  return (
    <tr
      className="account"
      data-id={a.id}
      onKeyDown={(e) => {
        if (e.key === "F2" && !(e.target as Element).matches("input,.nickname"))
          e.currentTarget.querySelector<HTMLButtonElement>(".nickname")?.click();
      }}
    >
      <td>
        <div className="name-cell">
          <Editable id={a.id} part="name" value={a.name} save={(v) => api.renameAccount(a.id, v)} />
        </div>
      </td>
      <td>
        <div className="identity">
          <Editable id={a.id} part="identity" value={a.user} save={(v) => api.setUser(a.id, v)} />
        </div>
      </td>
      {s.pc !== "cafe" && (
        <td>
          <div className="secret">
            <Editable
              id={a.id}
              part="secret"
              value=""
              saved={a.saved}
              save={(v) => api.setPassword(a.id, v)}
            />
          </div>
        </td>
      )}
      <td>
        <div className="login-cell">
          {a.login === "otp" ? (
            <Otp a={a} />
          ) : (
            <>
              <State {...a.word} />
              {a.login === "out" && (
                <Button
                  cmd={"login:" + a.id}
                  tone={a.word.tone === "muted" ? "neutral" : undefined}
                  aria-label={a.name + " 로그인"}
                  onClick={() => api.login(a.id)}
                >
                  로그인
                </Button>
              )}
            </>
          )}
        </div>
      </td>
      <td>
        <div className="client-cell">
          <Assignment a={a} />
        </div>
      </td>
      <td>
        <div className="actions">
          <Remove kind="account" id={a.id} name={a.name} off={a.busy ? "클라 사용 중" : null}>
            <Globe a={a} />
          </Remove>
        </div>
      </td>
    </tr>
  );
}
function NewAccount() {
  const { api, s, go, adding } = useView();
  const [name, set] = useState(""),
    [forced, force] = useState(false);
  const user = useRef<HTMLInputElement>(null),
    secret = useRef<HTMLInputElement>(null);
  const error = nameError(s.accounts, name.trim());
  async function add() {
    if (error) {
      force(true);
      return;
    }
    const result = api.addAccount(
      { name: name.trim(), user: user.current!.value.trim(), password: secret.current?.value || "" },
      adding,
    );
    if (secret.current) secret.current.value = "";
    await result;
    if (adding !== null) {
      go(0);
      after("menu:" + adding);
      return;
    }
    if (!user.current) return;
    user.current.value = "";
    set("");
    force(false);
    focus("#new-name");
    const list = user.current.closest(".account-list");
    if (list) list.scrollTop = list.scrollHeight;
  }
  return (
    <tr
      className="draft"
      onKeyDown={(e) => {
        if (e.key === "Enter" && !e.nativeEvent.isComposing && e.target instanceof HTMLInputElement) {
          e.preventDefault();
          void add();
        }
      }}
    >
      <td>
        <div className="name-cell">
          <Field
            id="new-name"
            className="new-name"
            aria-label="계정 별명"
            placeholder="계정 별명"
            maxLength={18}
            value={name}
            onChange={(e) => set(e.target.value)}
            error={name.trim() || forced ? error : ""}
          />
        </div>
      </td>
      <td>
        <div className="identity">
          <Field
            ref={user}
            className="plain new-identity"
            aria-label="아이디"
            placeholder="아이디"
            data-edit="identity"
            maxLength={40}
          />
        </div>
      </td>
      {s.pc !== "cafe" && (
        <td>
          <div className="secret">
            <Field
              ref={secret}
              className="plain new-secret"
              aria-label="비밀번호"
              placeholder="비밀번호"
              type="password"
              data-edit="secret"
            />
          </div>
        </td>
      )}
      <td>
        <div />
      </td>
      <td>
        <div />
      </td>
      <td>
        <div className="actions">
          <Button cmd="add-row" off={error || null} onClick={add}>
            등록
          </Button>
        </div>
      </td>
    </tr>
  );
}
export function Accounts() {
  const { s, adding } = useView(),
    publicPC = s.pc === "cafe";
  useLayoutEffect(() => {
    if (adding != null) focus("#new-name");
  }, [adding]);
  return (
    <section className="stage">
      <h1>계정</h1>
      <div className="account-list">
        <Table
          kind={publicPC ? "accounts public" : "accounts"}
          label="계정"
          headers={["별명", "아이디", ...(publicPC ? [] : ["비밀번호"]), "로그인 상태", "클라 배정"]}
        >
          {s.accounts.map((a) => (
            <AccountRow a={a} key={a.id} />
          ))}
          <NewAccount />
        </Table>
      </div>
    </section>
  );
}
function NewLink() {
  const { api } = useView();
  const [name, set] = useState(""),
    [url, change] = useState(""),
    [forced, force] = useState(false);
  const issue = urlError(url.trim()),
    empty = !name.trim();
  async function add() {
    if (empty || issue) {
      force(true);
      return;
    }
    const id = await api.addLink(name.trim(), url.trim());
    set("");
    change("");
    force(false);
    if (document.querySelector(".link-name")) focus(".link-name");
    else after("edit-name:" + id);
  }
  return (
    <tr
      className="draft"
      onKeyDown={(e) => {
        if (e.key === "Enter" && !e.nativeEvent.isComposing && e.target instanceof HTMLInputElement) {
          e.preventDefault();
          void add();
        }
      }}
    >
      <td>
        <div className="name-cell">
          <Field
            className="plain link-name"
            aria-label="바로가기 이름"
            placeholder="이름"
            maxLength={18}
            data-part="name"
            value={name}
            onChange={(e) => set(e.target.value)}
            error={(forced || name) && empty ? "이름 입력 필요" : ""}
          />
        </div>
      </td>
      <td>
        <div className="url-cell">
          <Field
            className="plain link-url"
            aria-label="바로가기 주소"
            placeholder="주소"
            maxLength={512}
            data-part="url"
            value={url}
            onChange={(e) => change(e.target.value)}
            error={forced || name || url ? issue : ""}
          />
        </div>
      </td>
      <td>
        <div className="actions">
          <Button cmd="link-add" off={empty ? "이름 입력 필요" : issue || null} onClick={add}>
            추가
          </Button>
        </div>
      </td>
    </tr>
  );
}
export function Links() {
  const { s, api } = useView();
  return (
    <Table kind="links compact" label="바로가기" headers={["이름", "주소"]}>
      {s.links.map((l) => (
        <tr data-id={l.id} key={l.id}>
          <td>
            <div className="name-cell">
              <Editable
                id={l.id}
                part="link"
                value={l.name}
                save={(name) => api.changeLink(l.id, { name })}
              />
            </div>
          </td>
          <td>
            <div className="url-cell">
              <Editable id={l.id} part="url" value={l.url} save={(url) => api.changeLink(l.id, { url })} />
            </div>
          </td>
          <td>
            <div className="actions">
              <Remove kind="link" id={l.id} name={l.name} />
            </div>
          </td>
        </tr>
      ))}
      {s.links.length < 4 && <NewLink />}
    </Table>
  );
}
