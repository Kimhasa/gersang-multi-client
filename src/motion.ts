import { useLayoutEffect, useRef } from "react";
import type { Snapshot } from "./types";

// Animate changes, never a periodic resend of the same snapshot.
function animate(selector: string, cls: string) {
  const node = document.querySelector(selector);
  if (!node || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  node.classList.add(cls);
  const cleanup = () => node.classList.remove(cls);
  Promise.allSettled(
    node
      .getAnimations({ subtree: true })
      .filter((a) => a.effect?.getComputedTiming().iterations !== Infinity)
      .map((a) => a.finished),
  ).then(cleanup);
}
export function useMotion(s: Snapshot, page: number) {
  const view = page || (s.create ? "create" : s.install ? "install" : "clients");
  const foot = (s.create || s.install || s).foot;
  const prev = useRef({ s, view, foot });
  useLayoutEffect(() => {
    const old = prev.current;
    prev.current = { s, view, foot };
    if (view !== old.view) {
      animate("main", "view-in");
      return;
    }
    if (page) return;
    if (s.create?.path !== old.s.create?.path)
      document.querySelectorAll<HTMLElement>(".checks .row").forEach((row, i) => {
        row.style.setProperty("--m-index", String(i));
        animate(".checks .row:nth-child(" + (i + 1) + ")", "checking");
      });
    if (foot.failed && !old.foot.failed) animate(".foot", "alert-once");
    else if (foot.action.label !== old.foot.action.label)
      animate(".foot", foot.tone === "good" ? "result" : "changed");
    if (foot.title !== old.foot.title && foot.look !== "rate") animate(".status b", "counted");
    s.clients.forEach((c, i) => {
      const previous = old.s.clients[i],
        card = 'article[data-slot="' + i + '"]';
      if (c.status.text !== previous.status.text) {
        animate(card + " .state", "changed");
        animate(card + " .action", "changed");
        if (c.live) animate(card, "result");
        else if (c.status.tone === "bad") animate(card, "alert-once");
      }
      if (c.account !== previous.account || c.login?.text !== previous.login?.text) {
        animate(card + " .select", "picked");
        animate(card + " .login-line", "changed");
      }
    });
  }, [s, page, view, foot]);
}
