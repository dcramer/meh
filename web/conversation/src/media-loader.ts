import { el } from "./dom.ts";
import type { Send } from "./markdown-view.ts";
import { ask, drawNotNow, isCleared, wasCleared } from "./media-store.ts";
import type { Comes } from "./proto.ts";
import { Ring } from "./progress-ring.ts";

export type File = { at: string; bytes: number };
type Heard = (comes: Comes) => void;
type Wanted = { bytes: number; again: boolean; isAsked: boolean; last: Comes | null; heard: Set<Heard> };
type Does = { here(wasHere: boolean, isWanted: () => boolean): boolean | Promise<boolean>; cleared(): void };

const AT_ONCE = 6;
const CLEARED = 410;

const wanted = new Map<string, Wanted>();
let send: Send = () => {};
let reading: Promise<unknown> = Promise.resolve();

export const bringsWith = (how: Send) => void (send = how);

function asksNext() {
  let left = AT_ONCE - [...wanted.values()].filter(({ isAsked }) => isAsked).length;
  for (const [file, its] of wanted) {
    if (its.isAsked) continue;
    if (left-- <= 0) return;
    its.isAsked = true;
    send({ call: "bringMedia", file, bytes: its.bytes, again: its.again });
  }
}

function bring({ at, bytes }: File, again: boolean, heard: Heard): () => void {
  const its = wanted.get(at) ?? { bytes, again, isAsked: false, last: null, heard: new Set() };
  wanted.set(at, its);
  its.heard.add(heard);
  if (again && its.last?.is === "stalled") {
    send({ call: "leaveMedia", file: at });
    Object.assign(its, { again, isAsked: false, last: null });
  }
  if (its.last) heard(its.last);
  asksNext();
  return () => {
    its.heard.delete(heard);
    if (!its.heard.size) leave(at, its);
  };
}

function leave(at: string, its: Wanted) {
  if (wanted.get(at) !== its) return;
  wanted.delete(at);
  if (its.isAsked) send({ call: "leaveMedia", file: at });
  asksNext();
}

export function mediaComes(at: string, comes: Comes) {
  const its = wanted.get(at);
  if (!its) return;
  its.last = comes;
  if (comes.is === "cleared") wasCleared(at);
  if (comes.is === "cleared" || comes.is === "failed") leave(at, its);
  for (const heard of [...its.heard]) heard(comes);
}

export function leaveAll() {
  for (const [at, its] of [...wanted]) leave(at, its);
}

export function read(at: string): Promise<Blob | null> {
  const mine = reading.then(async () => {
    const { status, body } = await ask(at);
    if (status === CLEARED) wasCleared(at);
    return body;
  });
  reading = mine;
  return mine;
}

const canTryAgain = (what: string, again: () => void) => [el("span", {}, what), " ", el("button", { class: "link", onclick: again }, "Try again")];

export class Arrival {
  readonly line: HTMLElement;
  #ring = new Ring();
  #leave: (() => void) | null = null;
  #run = 0;

  constructor(line: HTMLElement) {
    this.line = line;
  }

  start(file: File, does: Does) {
    this.stop();
    if (isCleared(file.at)) return does.cleared();
    this.#begin(file, does, false);
  }

  stop() {
    this.#run++;
    this.#leave?.();
    this.#leave = null;
    this.line.replaceChildren();
  }

  says(what: string, again: () => void) {
    this.stop();
    this.line.replaceChildren(...canTryAgain(what, again));
  }

  #begin(file: File, does: Does, again: boolean) {
    this.#leave?.();
    const run = ++this.#run;
    let wasHere = !again;
    const tryAgain = () => this.#begin(file, does, true);
    const heard = async (comes: Comes) => {
      if (run !== this.#run) return;
      if (comes.is === "here") {
        const isThere = await does.here(wasHere, () => run === this.#run);
        if (run !== this.#run) return;
        if (isThere) return this.stop();
        this.#leave?.();
        this.#leave = null;
        return this.#shows({ is: isCleared(file.at) ? "cleared" : "failed" }, tryAgain, does);
      }
      wasHere = false;
      this.#shows(comes, tryAgain, does);
    };
    this.#leave = bring(file, again, (comes) => void heard(comes));
  }

  #shows(comes: Exclude<Comes, { is: "here" }>, tryAgain: () => void, does: Does) {
    switch (comes.is) {
      case "coming":
        this.#ring.shows(comes.part, comes.words);
        if (this.#ring.el.parentElement !== this.line) this.line.replaceChildren(this.#ring.el);
        return;
      case "stalled":
        return this.line.replaceChildren(...canTryAgain(`Stalled at ${comes.words}.`, tryAgain));
      case "failed":
        return this.line.replaceChildren(...drawNotNow(tryAgain));
      case "cleared":
        this.stop();
        does.cleared();
    }
  }
}
