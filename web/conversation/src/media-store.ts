import { whyNot } from "./remote-host.ts";
import { type IconName, el, icon } from "./dom.ts";
import { isWords } from "./cards/mime.ts";
import { target } from "./markdown.ts";
import { resetSessionBandwidth } from "./media/abr.ts";
import type { Block, Data, Id } from "./proto.ts";

const PASTED = "file:///pasted.txt";

const cleared = new Set<string>();
const waiting = new Map<HTMLElement, () => void>();
let thread: Id | null = null;
let hasExpired = false;
let resize = (change: () => void) => change();

export const blobUrl = ({ blob }: Extract<Data, { blob: unknown }>, mark?: string) => `/blob/${thread}/${encodeURIComponent(blob.id)}${mark ? `/${mark}` : ""}`;
export const fileUrl = (path: string) => `/file/${thread}/${encodeURIComponent(path)}`;
export const videoBlobUrl = (id: string) => `/video/blob/${thread}/${encodeURIComponent(id)}`;

export function setThread(next: Id) {
  if (thread !== next) resetSessionBandwidth();
  thread = next;
  waiting.clear();
}

export function setExpired(next: boolean): boolean {
  const isNews = next !== hasExpired;
  hasExpired = next;
  return isNews;
}

export function wentWithThread(block: Block): boolean {
  if (!hasExpired) return false;
  switch (block.type) {
    case "text":
    case "structured":
      return false;
    case "resource":
      return block.uri !== PASTED || !isWords(block.data);
    case "resource_link":
      return !leadsToTheWeb(block.uri);
    default:
      return true;
  }
}

function leadsToTheWeb(address: string): boolean {
  const to = target(address);
  return to !== null && "url" in to;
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

const fileAt = (from: string) => (from.startsWith("/file/") ? from : from.split("/").slice(2, 4).join("/"));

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
  return el("p", { class: "gone" }, icon(kind), el("span", {}, `${what} expired`));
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
