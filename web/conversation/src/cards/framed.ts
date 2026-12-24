import { Arrival, type File, read } from "../arrival.ts";
import { type IconName, el, icon } from "../dom.ts";
import { blobUrl, redraw, whenBack } from "../missing.ts";
import { PictureView, tellDrawn } from "../picture.ts";
import type { Block, Data } from "../proto.ts";
import type { Its } from "./component.ts";

export const TALLEST_IN_THREAD = { desktop: 320, mobile: 240 };
const LINGER_MS = 1000;
const GOODBYE_MS = 500;
const ANSWERS_WITHIN_MS = 1000;
const CANT_RUN = "Apps can't run here. Open it on another device.";

export type Need = { file: File; takes?(body: Blob): boolean | Promise<boolean> };
export type Preview = { of: Block; opens: string; icon: IconName };

export const fileOf = (data: Data, mark?: string): File | null => ("blob" in data ? { at: blobUrl(data, mark), bytes: data.blob.bytes } : null);

export abstract class Framed {
  readonly el: HTMLElement;
  protected readonly its: Its;
  protected readonly stage = el("div", { class: "stage" });
  protected frame: HTMLIFrameElement | null = null;
  protected hasAnswered = false;
  readonly #saysItsDrawn: boolean;
  #still: PictureView | null = null;
  #opens: HTMLButtonElement | null = null;
  #arrival: Arrival;
  #isSeen = false;
  #leaving: ReturnType<typeof setTimeout> | undefined;
  #isDrawn: ((isDrawn: boolean) => void) | null = null;

  constructor(its: Its, { saysItsDrawn, preview }: { saysItsDrawn: boolean; preview: Preview | null }) {
    this.its = its;
    this.#saysItsDrawn = saysItsDrawn;
    const line = its.line ?? el("p", { class: saysItsDrawn ? "viewer-line" : "still" });
    this.#arrival = new Arrival(line);
    this.el = el("div", { class: saysItsDrawn ? "frame viewed" : "frame" }, this.stage);
    if (preview) this.#shows(preview);
    if (saysItsDrawn && !its.line) this.el.append(line);
  }

  protected abstract title: string;
  protected abstract address(): string | null;
  protected abstract needs(): Need[];
  protected abstract height(): number;
  protected abstract saysGoodbye(): boolean;
  protected abstract words(): string;
  abstract receive(data: unknown): void;
  abstract changed(): void;

  #shows({ of, opens, icon: shape }: Preview) {
    const { name, isWhole } = this.its;
    const found = (trouble: string) => {
      if (trouble === "cleared") redraw(() => this.its.cleared());
      else if (trouble === "not now") whenBack(this.el, () => void still.bring());
    };
    const still = new PictureView(of, { alt: name, waits: true, found });
    this.#still = still;
    this.stage.append(still.el);
    this.#opens = el("button", { class: "opens-viewer", hidden: isWhole, title: opens, label: `${opens}: ${name}`, onclick: () => this.#start() }, el("span", {}, icon(shape)));
    this.el.append(this.#opens);
  }

  get #startsItself() {
    return !this.#opens || this.its.isWhole;
  }

  begin() {
    this.#rests();
    this.fit();
  }

  owns(source: MessageEventSource | null): boolean {
    return source !== null && source === this.frame?.contentWindow;
  }

  seen(visible: boolean) {
    clearTimeout(this.#leaving);
    this.#isSeen = visible;
    if (!visible) this.#leaving = setTimeout(() => this.#leave(), LINGER_MS);
    else if (this.#startsItself) this.#start();
  }

  #start() {
    if (this.frame) return;
    if (!this.address()) return this.#rests(CANT_RUN);
    const hadFocus = document.activeElement === this.#opens;
    const began = performance.now();
    if (this.#opens) this.#opens.hidden = true;
    this.#brings(this.needs(), (wasHere) => {
      if (!this.#still) return;
      if (hadFocus) this.frame?.focus({ preventScroll: true });
      tellDrawn({ what: "light", ms: performance.now() - began, wasHere });
    });
  }

  #brings([need, ...more]: Need[], drawn: (wasHere: boolean) => void) {
    if (!need) return void this.#show();
    const here = async (wasHere: boolean, isWanted: () => boolean) => {
      if (need.takes) {
        const body = await read(need.file.at);
        if (!body || !isWanted() || !(await need.takes(body)) || !isWanted()) return false;
      }
      if (more.length) {
        queueMicrotask(() => this.#isSeen && this.#brings(more, drawn));
        return true;
      }
      const isThere = await this.#show();
      if (isThere && this.frame) drawn(wasHere);
      return isThere;
    };
    this.#arrival.start(need.file, { here, cleared: () => redraw(() => this.its.cleared()) });
  }

  #show(): boolean | Promise<boolean> {
    const address = this.address();
    if (this.frame || !address || (this.#startsItself && !this.#isSeen)) return true;
    const frame = el("iframe", { title: this.title });
    frame.setAttribute("sandbox", "allow-scripts allow-forms");
    frame.referrerPolicy = "no-referrer";
    frame.src = address;
    this.frame = frame;
    this.hasAnswered = false;
    if (!this.#saysItsDrawn) {
      const goesIn = () => {
        this.stage.replaceChildren(frame);
        this.fit();
      };
      if (this.needs().length) redraw(goesIn);
      else goesIn();
      return true;
    }
    return new Promise((isDrawn) => {
      this.#isDrawn = isDrawn;
      frame.onload = () => setTimeout(() => !this.hasAnswered && frame === this.frame && this.fails(), ANSWERS_WITHIN_MS);
      this.stage.append(frame);
    });
  }

  protected drawn() {
    if (!this.#saysItsDrawn) return;
    this.el.classList.add("live");
    this.#isDrawn?.(true);
    this.#isDrawn = null;
  }

  protected fails() {
    this.el.classList.remove("live");
    this.frame?.remove();
    this.frame = null;
    this.hasAnswered = false;
    this.#isDrawn?.(false);
    this.#isDrawn = null;
  }

  #leave() {
    if (!this.frame || !this.saysGoodbye()) return this.stop();
    this.#leaving = setTimeout(() => this.stop(), GOODBYE_MS);
  }

  stop() {
    clearTimeout(this.#leaving);
    this.#arrival.stop();
    this.#isSeen = false;
    this.fails();
    this.#rests();
  }

  protected left() {
    const isBack = this.#isSeen;
    this.stop();
    if (!isBack) return;
    this.#isSeen = true;
    this.#start();
  }

  #rests(say?: string) {
    if (this.#opens) this.#opens.hidden = this.#startsItself;
    if (say && this.#saysItsDrawn) this.#arrival.line.replaceChildren(el("span", {}, say));
    if (!this.#saysItsDrawn) this.stage.replaceChildren(el("p", { class: "still" }, say ?? this.words()), this.#arrival.line);
  }

  fit() {
    if (!this.its.isWhole) this.stage.style.height = `${this.height()}px`;
  }

  protected post(message: object, moves: Transferable[] = []) {
    this.frame?.contentWindow?.postMessage({ jsonrpc: "2.0", ...message }, "*", moves);
  }
}
