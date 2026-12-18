import { type Measured, isNewHeight } from "./height.ts";

const root = document.documentElement;

function wear(theme: unknown) {
  if (theme === "light" || theme === "dark") root.dataset.theme = theme;
}

let last: Measured | null = null;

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
  if (isNews) parent.postMessage({ jsonrpc: "2.0", method: "ui/notifications/size-changed", params: { height: now.height } }, "*");
}

wear(location.hash.slice(1));
addEventListener("message", ({ source, data }) => {
  if (source === parent && data?.method === "ui/notifications/host-context-changed") wear(data.params?.theme);
});
addEventListener("DOMContentLoaded", () => {
  const sizes = new ResizeObserver(measure);
  sizes.observe(root);
  sizes.observe(document.body);
});
addEventListener("load", measure);
