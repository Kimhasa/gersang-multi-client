import { useEffect, useState } from "react";
import { useView, slots, useConfirm } from "./session";
import { Row, Group, Press, Picker, Choice, Button, State } from "./ui";
import { PathBox } from "./Folders";
import { Links } from "./Accounts";
import type { Theme } from "./types";

const themes: Record<Theme, string> = { light: "라이트", dark: "다크", system: "윈도우 설정 사용" };
const locked = "PC방에서 사용 불가";
export function Toggle({
  name,
  label,
  off = false,
}: {
  name: "start" | "tray" | "lock" | "move" | "notify" | "download";
  label: string;
  off?: boolean;
}) {
  const { s, api } = useView();
  const on = !off && s.settings[name];
  return (
    <Row label={label} className={off ? "disabled" : ""}>
      <Button
        cmd={"toggle:" + name}
        tone="quiet"
        role="switch"
        className="switch"
        aria-checked={on}
        aria-label={label}
        off={off ? locked : null}
        onClick={() => api.setSettings({ [name]: !on })}
      >
        <i />
      </Button>
    </Row>
  );
}
function Privacy() {
  const { s, api } = useView(),
    { cmd, ask, erase } = useConfirm(),
    cafe = s.pc === "cafe",
    changing = cmd === "environment:cafe";
  const wipe = "모든 계정 로그아웃 및 비밀번호 삭제";
  return (
    <div className="privacy">
      <Row label="PC 사용 환경">
        <div
          className="pair"
          role="group"
          aria-label={changing ? "PC방 변경 및 로그인 정보 삭제 확인" : "PC 사용 환경"}
        >
          {changing && (
            <Button
              cmd="erase-public"
              className="confirm-in"
              onClick={() => erase(() => api.setPc("cafe"), wipe)}
            >
              {wipe}
            </Button>
          )}
          <Press
            cmd="environment:home"
            size="default"
            aria-label="PC 사용 환경 내 PC"
            className="pc-option"
            aria-pressed={!cafe}
            onClick={() => {
              if (cafe) void api.setPc("home");
            }}
          >
            내 PC
          </Press>
          {changing ? (
            <Button cmd="keep-privacy" className="keep-public">
              취소
            </Button>
          ) : (
            <Press
              cmd="environment:cafe"
              size="default"
              aria-label="PC 사용 환경 PC방"
              className="pc-option"
              aria-pressed={cafe}
              onClick={() => {
                if (!cafe) ask("environment:cafe");
              }}
            >
              PC방
            </Press>
          )}
        </div>
      </Row>
      {!cafe && (
        <Row label="로그인 정보">
          {cmd === "wipe" ? (
            <div className="confirm confirm-in" role="group" aria-label="로그인 정보 삭제 확인">
              <Button cmd="erase-wipe" onClick={() => erase(() => api.wipeLogins(), wipe)}>
                {wipe}
              </Button>
              <Button cmd="keep-privacy" className="keep-wipe">
                취소
              </Button>
            </div>
          ) : (
            <Button
              cmd="wipe"
              tone="danger"
              off={s.loginsKept ? null : "저장된 로그인 정보 없음"}
              onClick={() => ask("wipe")}
            >
              로그인 정보 삭제
            </Button>
          )}
        </Row>
      )}
    </div>
  );
}
function AppVersion() {
  const {
    s: {
      app: { version, update: u },
    },
    api,
  } = useView();
  return (
    <Row label="앱 버전">
      <div className="pair">
        <span className="value">{version}</span>
        {u && (
          <>
            {u.state === "offered" && <span className="good">업데이트 {u.version}</span>}
            {u.state === "failed" && <State text="다운로드 실패" icon="circle-x" tone="bad" />}
            {u.state === "ready" && <State text={u.version + " 다운로드 완료"} icon="check" tone="good" />}
            {u.state === "downloading" ? (
              <State text={"다운로드 중 " + u.percent + "%"} icon="loader" />
            ) : (
              <Button cmd="download" onClick={() => api.updateApp()}>
                {u.state === "ready" ? "다시 시작" : u.state === "failed" ? "다시 시도" : "업데이트"}
              </Button>
            )}
          </>
        )}
      </div>
    </Row>
  );
}
function CodeRow({ mode, name }: { mode: string; name: string }) {
  const { s, setDialog } = useView(),
    [notice, set] = useState(0),
    off = mode === "export" && s.pc === "cafe";
  useEffect(() => {
    const done = () => set(Date.now());
    window.addEventListener("done-" + mode, done);
    return () => window.removeEventListener("done-" + mode, done);
  }, [mode]);
  useEffect(() => {
    if (notice) {
      const id = setTimeout(() => set(0), 5000);
      return () => clearTimeout(id);
    }
  }, [notice]);
  return (
    <Row label={"설정 " + name} className={off ? "disabled" : ""}>
      <div className="pair">
        <span role="status" data-notice={mode}>
          {!!notice && (
            <State
              text={mode === "export" ? "설정 코드 복사 완료" : "가져오기 완료"}
              icon="check"
              tone="good"
            />
          )}
        </span>
        <Button
          cmd={"code-" + mode}
          aria-label={"설정 " + name}
          off={off ? locked : null}
          onClick={() => setDialog(mode)}
        >
          {name}
        </Button>
      </div>
    </Row>
  );
}
export function Settings() {
  const { api, s, go } = useView(),
    { theme } = s.settings,
    cafe = s.pc === "cafe";
  return (
    <section className="stage">
      <h1>설정</h1>
      <div className="settings">
        <div>
          <Group label="게임">
            {slots.map((i) => {
              const name = i ? s.clients[i].name + " 폴더" : "게임 폴더";
              return (
                <Row key={i} label={name}>
                  <PathBox
                    label={name}
                    cmd={i ? "create:" + i : "set-folder"}
                    row={s.folders[i]}
                    click={() => {
                      if (i) {
                        go(0);
                        void api.openCreate(i);
                      } else void api.pickGame();
                    }}
                  />
                </Row>
              );
            })}
            <Row label="게임 파일 검사">
              <div className="pair">
                <span className="secondary" id="check-reason">
                  {s.checkOff}
                </span>
                <Button
                  cmd="check-files"
                  off={s.checkOff}
                  onClick={() => {
                    go(0);
                    void api.checkFiles();
                  }}
                >
                  검사
                </Button>
              </div>
            </Row>
          </Group>
          <Group label="바로가기">
            <Links />
          </Group>
        </div>
        <div>
          <Group label="앱">
            <Privacy />
            <Row label="앱 테마">
              <Picker cmd="theme" label="앱 테마" text={themes[theme]}>
                {(["light", "dark", "system"] as const).map((k) => (
                  <Choice
                    key={k}
                    cmd={"color:" + k}
                    aria-checked={k === theme}
                    onClick={() => api.setSettings({ theme: k })}
                  >
                    {themes[k]}
                  </Choice>
                ))}
              </Picker>
            </Row>
            <Toggle name="start" label="윈도우 시작 시 앱 실행" off={cafe} />
            <Toggle name="tray" label="앱 창 닫기 시 트레이로 최소화" off={cafe} />
            <Toggle name="download" label="게임 패치 자동 다운로드" off={cafe} />
            <Toggle name="notify" label="앱 업데이트 알림" />
            <AppVersion />
          </Group>
          <Group label="설정 코드">
            <CodeRow mode="export" name="내보내기" />
            <CodeRow mode="import" name="가져오기" />
          </Group>
        </div>
      </div>
    </section>
  );
}
