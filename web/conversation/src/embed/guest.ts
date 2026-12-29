import type { Look } from "../proto.ts";
import { wear } from "../apply-theme.ts";
import { type Measured, isNewHeight } from "./auto-height.ts";

const root = document.documentElement;

let last: Measured | null = null;
let isHandled = false;

function measure() {
  const hasNoSizeYet = innerWidth === 0 || innerHeight === 0;
  if (hasNoSizeYet) return;
  const scrollbar = innerHeight - root.clientHeight;
  const below = root.scrollHeight > root.clientHeight ? root.scrollHeight : 0;
  const now = {
    height: Math.ceil(Math.max(root.getBoundingClientRect().height, below)) + scrollbar,
    width: innerWidth,
    view: innerHeight,
  };
  const isntLaidOutYet = now.height === 0;
  if (isntLaidOutYet) return;
  const isNews = isNewHeight(last, now);
  last = now;
  if (isNews) parent.postMessage({ jsonrpc: "2.0", method: "ui/notifications/size-changed", params: { height: now.height, isUsed: isHandled || (navigator.userActivation?.hasBeenActive ?? false) } }, "*");
}

wear(root, JSON.parse(decodeURIComponent(location.hash.slice(1))) as Look);
addEventListener("message", ({ source, data }) => {
  if (source === parent && data?.method === "ui/notifications/host-context-changed") wear(root, data.params.look as Look);
});
addEventListener("pointerdown", () => (isHandled = true), true);
addEventListener("pointercancel", () => (isHandled = false), true);
addEventListener("DOMContentLoaded", () => {
  const sizes = new ResizeObserver(measure);
  sizes.observe(root);
  sizes.observe(document.body);
});
addEventListener("load", measure);
