import { useEffect, useLayoutEffect, useState, useRef, type CSSProperties } from "react";
import { createRoot } from "react-dom/client";
import { inApp, site } from "../tauri";
import { useColor, Button, State } from "../ui";
import type { SiteView } from "../types";
import "../app.css";

const api =
  !inApp && (import.meta.env.DEV || import.meta.env.MODE === "standins")
    ? (await import("../standins/site")).api
    : site;

function Bar({ view: v }: { view: SiteView }) {
  const bar = useRef<HTMLDivElement>(null),
    color = useColor(v.theme);
  useLayoutEffect(() => {
    const node = bar.current!;
    let reported = 0,
      scale: MediaQueryList | undefined;
    function fit() {
      // In pixels of the screen. The app does not know how large Windows is told to have text.
      const height = Math.ceil(node.getBoundingClientRect().height * devicePixelRatio);
      if (height !== reported) {
        reported = height;
        api.fit(height);
      }
    }
    function rescale() {
      scale?.removeEventListener("change", rescale);
      scale = matchMedia("(resolution: " + devicePixelRatio + "dppx)");
      scale.addEventListener("change", rescale);
      fit();
    }
    const observer = new ResizeObserver(fit);
    observer.observe(node);
    rescale();
    return () => {
      observer.disconnect();
      scale?.removeEventListener("change", rescale);
    };
  }, []);
  return (
    <div ref={bar} className="app site" data-color={color}>
      <div className="web-bar">
        <div
          className="tabs"
          role="tablist"
          aria-label="계정"
          style={{ "--count": v.tabs.length || 1 } as CSSProperties}
          onKeyDown={(e) => {
            if (!["ArrowRight", "ArrowLeft", "Home", "End"].includes(e.key)) return;
            e.preventDefault();
            const tabs = Array.from(e.currentTarget.querySelectorAll("button")),
              i = tabs.indexOf(e.target as HTMLButtonElement);
            const target =
              tabs[
                e.key === "Home"
                  ? 0
                  : e.key === "End"
                    ? tabs.length - 1
                    : (i + (e.key === "ArrowRight" ? 1 : -1) + tabs.length) % tabs.length
              ];
            target?.focus();
            target?.click();
          }}
        >
          {v.tabs.map((t) => (
            <Button
              key={t.id}
              cmd={"tab:" + t.id}
              className="tab"
              role="tab"
              tone="quiet"
              size="large"
              aria-selected={t.id === v.open}
              tabIndex={t.id === v.open ? 0 : -1}
              title={t.name}
              onClick={() => api.tab(t.id)}
            >
              <span className="tab-name clip">{t.name}</span>
              {t.state === "page" ? (
                <span className="secondary clip">{t.note}</span>
              ) : (
                <State
                  text={t.note}
                  icon={t.state === "pending" ? "loader" : "triangle-alert"}
                  tone={t.state === "waiting" ? "warn" : "muted"}
                />
              )}
            </Button>
          ))}
        </div>
      </div>
      <div className="web-tools">
        <div className="pair">
          <Button
            cmd="back"
            icon="arrow-left"
            tone="quiet"
            size="small"
            aria-label="뒤로"
            title="뒤로"
            className="icon-only"
            disabled={!v.canBack}
            onClick={() => api.back()}
          />
          <Button
            cmd="reload"
            icon="rotate-cw"
            tone="quiet"
            size="small"
            aria-label="새로 고침"
            title="새로 고침"
            className={"icon-only" + (v.loading ? " spin" : "")}
            onClick={() => api.reload()}
          />
        </div>
        <div className="pair shortcuts">
          {v.links.map((l) => (
            <Button
              key={l.id}
              cmd={"visit:" + l.id}
              tone="neutral"
              size="small"
              title={l.name + "  " + l.url}
              onClick={() => api.visit(l.id)}
            >
              <span className="clip">{l.name}</span>
            </Button>
          ))}
        </div>
        <div className="pair">
          {v.tabs.length > 1 && (
            <Button
              cmd="visit-all"
              className="for-all"
              icon="users"
              size="small"
              aria-label="현재 페이지를 모든 계정에서 열기"
              disabled={v.same}
              title={v.same ? "모든 계정에서 같은 페이지 표시 중" : "현재 페이지를 모든 계정에서 열기"}
              onClick={() => api.visitAll()}
            >
              <span>모든 계정에서 열기</span>
            </Button>
          )}
          <Button
            cmd="external"
            icon="external"
            className="icon-only"
            tone="quiet"
            size="small"
            aria-label="현재 페이지를 기본 브라우저로 열기"
            title="현재 페이지를 기본 브라우저로 열기"
            onClick={() => api.external()}
          />
        </div>
      </div>
    </div>
  );
}
function Root() {
  const [view, show] = useState<SiteView>();
  useEffect(() => api.watch(show), []);
  return view ? <Bar view={view} /> : null;
}
createRoot(document.getElementById("root")!).render(<Root />);
