import { whyNot } from "./computer.ts";
import { type IconName, el, icon } from "./dom.ts";
import type { Data, Id } from "./proto.ts";

export type Found = "here" | "cleared" | "not now";

const CLEARED = 410;
const cleared = new Set<string>();
const waiting = new Map<HTMLElement, () => void>();
let thread: Id | null = null;
let resize = (change: () => void) => change();

export const blobUrl = ({ blob }: Extract<Data, { blob: unknown }>) => `/blob/${thread}/${encodeURIComponent(blob.id)}`;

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

export async function bring(from: string): Promise<Response | null> {
  const response = await fetch(from).catch(() => null);
  if (response?.status === CLEARED) cleared.add(from);
  return response?.ok ? response : null;
}

export async function look(from: string, draw: (found: Found) => void) {
  const found = await find(from);
  redraw(() => draw(found));
}

async function find(from: string): Promise<Found> {
  if (!isBlob(from)) return "not now";
  if (isCleared(from)) return "cleared";
  const response = await bring(from);
  return response ? "here" : isCleared(from) ? "cleared" : "not now";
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
