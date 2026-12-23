import { whyNot } from "./computer.ts";
import { type IconName, el, icon } from "./dom.ts";
import type { Data, Id } from "./proto.ts";

export type Found = "here" | "cleared" | "not now";

const CLEARED = 410;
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

const isBlob = (from: string) => from.startsWith("/blob/");

export const isCleared = (from: string) => cleared.has(from);
export const wasCleared = (from: string) => void cleared.add(from);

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

export async function bring(from: string): Promise<Blob | null> {
  const { status, body } = await ask(from);
  if (status === CLEARED) cleared.add(from);
  return body;
}

export async function look(from: string, draw: (found: Found) => void) {
  const found = await find(from);
  redraw(() => draw(found));
}

async function find(from: string): Promise<Found> {
  if (!isBlob(from)) return "not now";
  if (isCleared(from)) return "cleared";
  const body = await bring(from);
  return body ? "here" : isCleared(from) ? "cleared" : "not now";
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
