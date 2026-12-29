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

function collapse(text: string | null | undefined, limit: number): string {
  const clean = (text ?? "").trim().replace(/\s+/g, " ");
  const chars = [...clean];
  return chars.length > limit ? `${chars.slice(0, limit).join("").trimEnd()}…` : clean;
}

function labelFor(node: Element): string {
  const direct =
    node.getAttribute("aria-label") ||
    node.getAttribute("title") ||
    node.getAttribute("alt") ||
    node.getAttribute("data-label") ||
    node.querySelector(":scope > title")?.textContent ||
    node.querySelector("h1, h2, h3, h4, h5, h6, figcaption, text")?.textContent;
  if (direct?.trim()) return collapse(direct, 120);
  const text = collapse(node.textContent, 80);
  if (text) return text;
  if (node.id) return `#${node.id.slice(0, 80)}`;
  return node.tagName.toLowerCase();
}

function hitAt(x: number, y: number): { label: string; tag: string; excerpt: string; rect: { left: number; top: number; width: number; height: number } } | null {
  if (typeof x !== "number" || typeof y !== "number" || !Number.isFinite(x) || !Number.isFinite(y)) return null;
  const nodes = document.elementsFromPoint(x, y);
  const target = nodes.find((el) => el !== document.documentElement && el !== document.body) ?? null;
  if (!target) return null;
  const rect = target.getBoundingClientRect();
  return {
    label: labelFor(target),
    tag: target.tagName.toLowerCase(),
    excerpt: collapse(target.textContent, 400),
    rect: { left: rect.left, top: rect.top, width: rect.width, height: rect.height },
  };
}

addEventListener("message", ({ source, data }) => {
  if (source !== parent || typeof data !== "object" || data === null) return;
  if (data.method === "ui/notifications/host-context-changed") {
    wear(root, data.params.look as Look);
    return;
  }
  if ((data.method === "meh/reply-pick" || data.method === "meh/reply-hover") && typeof data.id === "string") {
    const { x, y } = (data.params ?? {}) as { x?: number; y?: number };
    parent.postMessage({ jsonrpc: "2.0", id: data.id, result: hitAt(x ?? -1, y ?? -1) }, "*");
  }
});
addEventListener("pointerdown", () => (isHandled = true), true);
addEventListener("pointercancel", () => (isHandled = false), true);
addEventListener("DOMContentLoaded", () => {
  const sizes = new ResizeObserver(measure);
  sizes.observe(root);
  sizes.observe(document.body);
});
addEventListener("load", measure);
