import { useLayoutEffect, type ReactNode } from "react";
import { Button, Field, Press, Row, State, focus } from "./ui";
import { Icon } from "./icons";
import { useView, useConfirm } from "./session";
import type { Foot, FootAct, FolderRow } from "./types";

const commands: Partial<Record<FootAct, string>> = {
  "run-all": "all",
  "patch-pause": "patch",
  "install-open": "install-check",
  "install-pause": "install-toggle",
  create: "build",
};
export function Band({ foot, asking = false }: { foot: Foot; asking?: boolean }) {
  const { api, s, go } = useView();
  const {
    title,
    look,
    tone,
    tip,
    action: { does, label, off },
    size,
  } = foot;
  const reason = asking ? "폴더 삭제 여부 선택 필요" : null;
  function click() {
    if (asking) return;
    if (does === "add-account") go(1);
    void api.foot(does);
  }
  return (
    <>
      <div className={"line" + (foot.failed ? " failed" : "")}>
        <i style={{ width: foot.percent + "%" }} />
      </div>
      <footer className={"foot" + (tone === "good" ? " result" : "")}>
        <div className="status">
          <b className={look + " " + tone}>{title}</b>
          <span title={tip || undefined}>{s.closing || reason || foot.note}</span>
        </div>
        {size && (
          <div className="size">
            {size.done}
            {size.done && size.total && <i>/</i>}
            {size.total && <span className="good">{size.total}</span>}
          </div>
        )}
        <Button
          cmd={commands[does] ?? does}
          size="large"
          className="act"
          off={off}
          tone={["취소", "일시 정지"].includes(label) ? "neutral" : "action"}
          onClick={click}
        >
          {label}
        </Button>
      </footer>
    </>
  );
}
export function ShortPath({ path, overlay = false }: { path: string; overlay?: boolean }) {
  const cut = Math.max(0, path.lastIndexOf("\\")),
    name = path.slice(cut);
  return (
    <span className="path folder-path" aria-hidden={overlay || undefined} title={path}>
      <bdi className="clip">{path.slice(0, cut)}</bdi>
      <bdi>
        {name.length <= 16 ? (
          name
        ) : (
          <>
            <span className="clip">{name.slice(0, -8)}</span>
            <span>{name.slice(-8)}</span>
          </>
        )}
      </bdi>
    </span>
  );
}
export function PathBox({
  label,
  cmd,
  row,
  click,
}: {
  label: string;
  cmd: string;
  row: FolderRow;
  click: () => void;
}) {
  const { path, error, off, makes } = row,
    slot = cmd.startsWith("create:");
  const action = makes ? "생성" : path ? "폴더 변경" : "폴더 선택";
  return (
    <div className="pair pathbox">
      <Field
        className="read-path"
        value={path}
        aria-label={label}
        readOnly
        title={path}
        placeholder={slot ? "생성 전" : "게임 폴더 없음"}
        error={error}
      >
        {path.length > 18 && <ShortPath path={path} overlay />}
      </Field>
      <Button cmd={cmd} off={off} aria-label={label.replace(/ 폴더$/, "") + " " + action} onClick={click}>
        {action}
      </Button>
    </div>
  );
}
function Check({ label, bad = false, children }: { label: string; bad?: boolean; children: ReactNode }) {
  return (
    <Row
      label={
        <>
          <Icon name={bad ? "triangle-alert" : "check"} />
          {label}
        </>
      }
      className={bad ? "warn" : "pass"}
    >
      {children}
    </Row>
  );
}
export function Folders() {
  const { s, api } = useView(),
    confirm = useConfirm(),
    v = (s.create || s.install)!,
    c = s.create;
  const { path, pathError, off, drive, space, found } = v,
    asking = confirm.cmd === "confirm-folder" && found.removable && !found.deleting;
  const label = c ? "클라 폴더" : "게임 설치 폴더",
    title = c ? s.clients[c.slot].name + (c.changing ? " 폴더 변경" : " 생성") : "게임 설치";
  useLayoutEffect(() => {
    focus(
      ".method-option[aria-pressed=true]:enabled, .stage:not(:has(.method-option[aria-pressed=true]:enabled)) h1",
    );
  }, []);
  return (
    <>
      <section className="stage">
        <h1 tabIndex={-1}>{title}</h1>
        <div className="checks">
          <Check label={label} bad={!!pathError}>
            <PathBox
              label={label}
              row={{ path, error: pathError, off, makes: false }}
              cmd={c ? "change" : "install-path"}
              click={() => (c ? api.pickCreate() : api.pickInstall())}
            />
          </Check>
          {c && (
            <Check label="생성 방식">
              <div className="pair" role="group" aria-label="생성 방식">
                {(["link", "copy"] as const).map((method) => {
                  const name = method === "link" ? "용량 절약" : "전체 복사";
                  return (
                    <Press
                      key={method}
                      cmd={"method:" + method}
                      className="method-option"
                      size="default"
                      aria-pressed={c.method === method}
                      off={c.methodOff}
                      aria-label={"생성 방식 " + name}
                      onClick={() => api.setMethod(method)}
                    >
                      {name}
                    </Press>
                  );
                })}
              </div>
            </Check>
          )}
          <Check label="드라이브 형식" bad={drive.bad}>
            {drive.text}
          </Check>
          <Check label="여유 공간" bad={space.bad}>
            {space.text}
          </Check>
          <Check label="같은 이름의 폴더" bad={found.bad}>
            {found.deleting ? (
              <State text="삭제 중" icon="loader" />
            ) : asking ? (
              <div className="pair" role="group" aria-label={path + " 폴더 삭제 확인"}>
                <ShortPath path={path} />
                <Button
                  cmd="erase-folder"
                  aria-label={path + " 폴더 삭제 확정"}
                  off={off}
                  onClick={() => {
                    confirm.dismiss(false);
                    focus(".stage h1");
                    void (c ? api.deleteCreate() : api.deleteInstall());
                  }}
                >
                  폴더 삭제
                </Button>
                <Button cmd="keep-folder">취소</Button>
              </div>
            ) : (
              <div className="pair">
                {found.text}
                {found.removable && (
                  <Button
                    cmd="confirm-folder"
                    icon="trash-2"
                    tone="danger"
                    className="icon-only"
                    aria-label={path + " 폴더 삭제"}
                    off={off}
                    onClick={() => confirm.ask("confirm-folder")}
                  />
                )}
              </div>
            )}
          </Check>
        </div>
      </section>
      <Band foot={v.foot} asking={asking} />
    </>
  );
}
