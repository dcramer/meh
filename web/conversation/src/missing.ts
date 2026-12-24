import { whyNot } from "./computer.ts";
import { type IconName, el, icon } from "./dom.ts";
import type { Data, Id } from "./proto.ts";

const cleared = new Set<string>();
const waiting = new Map<HTMLElement, () => void>();
let thread: Id | null = null;
let resize = (change: () => void) => change();

export const blobUrl = ({ blob }: Extract<Data, { blob: unknown }>, mark?: string) => `/blob/${thread}/${encodeURIComponent(blob.id)}${mark ? `/${mark}` : ""}`;

export function setThread(next: Id) {
  thread = next;
  waiting.clear();
}

export function redrawsWith(how: typeof resize) {
  resize = how;
}

export const redraw = (change: () => void) => resize(change);

export function address(mime: string, data: Data, mark?: string): string {
  if ("blob" in data) return blobUrl(data, mark);
  const type = /^[\w.+-]+\/[\w.+-]+$/.test(mime) ? mime : "application/octet-stream";
  return "base64" in data
    ? `data:${type};base64,${data.base64}`
    : `data:${type};charset=utf-8,${encodeURIComponent(data.text)}`;
}

const fileAt = (from: string) => from.split("/").slice(2, 4).join("/");

export const isCleared = (from: string) => cleared.has(fileAt(from));
export const wasCleared = (from: string) => void cleared.add(fileAt(from));

export function ask(from: string): Promise<{ status: number; body: Blob | null }> {
  return new Promise((done) => {
    const asked = new XMLHttpRequest();
    asked.open("GET", from);
    asked.responseType = "blob";
    asked.onload = () => done({ status: asked.status, body: asked.status === 200 ? asked.response : null });
    asked.onerror = () => done({ status: 0, body: null });
    asked.send();
  });
}

export function drawCleared(what: string, kind: Extract<IconName, "noPicture" | "noFile">): HTMLElement {
  return el("p", { class: "gone" }, icon(kind), el("span", {}, `${what} cleared`));
}

export const whenBack = (node: HTMLElement, again: () => void) => void waiting.set(node, again);

export function drawNotNow(again: () => void): (Node | string)[] {
  const why = whyNot();
  whenBack(why, again);
  return [why, " ", el("button", { class: "link", onclick: () => {
    waiting.delete(why);
    again();
  } }, "Try again")];
}

export function triesAgain() {
  const all = [...waiting];
  waiting.clear();
  for (const [why, again] of all) if (why.isConnected) again();
}
