import { Arrival, type File, read } from "../arrival.ts";
import { type IconName, el, icon } from "../dom.ts";
import { blobUrl, redraw, whenBack } from "../missing.ts";
import { PictureView, tellDrawn } from "../picture.ts";
import type { Block, Data, FrameOf, MediaIs } from "../proto.ts";
import type { Its } from "./component.ts";

export const TALLEST_IN_THREAD = { desktop: 320, mobile: 240 };
const LINGER_MS = 1000;
const GOODBYE_MS = 500;
const ANSWERS_WITHIN_MS = 10_000;
const SHOWS_WITHIN_MS = 60_000;
const CANT_RUN = "This can't run here. Open it on another device.";

export type Need = { file: File; takes?(body: Blob): boolean | Promise<boolean> };
export type Preview = { of: Block; isTheFile: boolean; opens: string; icon: IconName };
type Ended = "live" | "gone" | "no answer";

export const fileOf = (data: Data, mark?: string): File | null => ("blob" in data ? { at: blobUrl(data, mark), bytes: data.blob.bytes } : null);

export const previewIn = (block: Block): Block | null => {
  const preview = "card" in block ? block.card?.preview : undefined;
  return preview ? { type: "image", ...preview } : null;
};

export abstract class Framed {
  readonly el: HTMLElement;
  protected readonly its: Its;
  protected readonly stage = el("div", { class: "stage" });
  protected frame: HTMLIFrameElement | null = null;
  protected hasAnswered = false;
  readonly #isViewed: boolean;
  #still: PictureView | null = null;
  #opens: HTMLButtonElement | null = null;
  #arrival: Arrival;
  #isSeen = false;
  #leaving: ReturnType<typeof setTimeout> | undefined;
  #ended: ((how: Ended) => void) | null = null;
  #late: ReturnType<typeof setTimeout>[] = [];
  #leaves: (() => void) | null = null;
  #hasLeft = false;

  constructor(its: Its, { isViewed, preview }: { isViewed: boolean; preview: Preview | null }) {
    this.its = its;
    this.#isViewed = isViewed;
    const line = its.line ?? el("p", { class: isViewed ? "viewer-line" : "still" });
    this.#arrival = new Arrival(line);
    this.el = el("div", { class: isViewed ? "frame viewed" : "frame" }, this.stage);
    if (preview) this.#shows(preview);
    if (isViewed && !its.line) this.el.append(line);
  }

  protected abstract title: string;
  protected abstract readonly page: FrameOf;
  protected abstract needs(): Need[];
  protected abstract height(): number;
  protected abstract saysGoodbye(): boolean;
  protected abstract words(): string;
  protected abstract readonly what: MediaIs;
  protected abstract receive(data: unknown): void;
  abstract changed(): void;

  #shows({ of, isTheFile, opens, icon: shape }: Preview) {
    const { name, isWhole } = this.its;
    const found = (trouble: string) => {
      if (trouble === "cleared" && isTheFile) redraw(() => this.its.cleared());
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

  get #isWanted() {
    return this.#isSeen || !this.#startsItself;
  }

  protected get isAwaited() {
    return !!this.#ended;
  }

  begin() {
    this.#rests();
    this.fit();
  }

  owns(source: MessageEventSource | null): boolean {
    return source !== null && source === this.frame?.contentWindow;
  }

  hears(data: unknown) {
    if ((data as { left?: unknown } | null)?.left === true) this.left();
    else this.receive(data);
  }

  protected get runs() {
    return this.page.is === "model" || this.its.frames.around.host.runsPages;
  }

  protected hash(): string {
    return "";
  }

  seen(visible: boolean) {
    clearTimeout(this.#leaving);
    this.#isSeen = visible;
    this.#hasLeft = false;
    if (!visible) this.#leaving = setTimeout(() => this.#leave(), LINGER_MS);
    else if (this.#startsItself) this.#start();
  }

  #start() {
    if (this.frame) return;
    if (!this.runs) return this.#rests(CANT_RUN);
    this.#arrival.stop();
    const hadFocus = document.activeElement === this.#opens;
    const began = performance.now();
    if (this.#opens) this.#opens.hidden = true;
    this.#brings(this.needs(), (wasHere) => {
      if (!this.#still) return;
      if (hadFocus) this.frame?.focus({ preventScroll: true });
      tellDrawn({ what: this.what, ms: performance.now() - began, wasHere });
    });
  }

  #brings([need, ...more]: Need[], drawn: (wasHere: boolean) => void) {
    if (!need) return void this.#goesLive(() => drawn(true));
    const here = async (wasHere: boolean, isWanted: () => boolean) => {
      if (need.takes) {
        const body = await read(need.file.at);
        if (!body || !isWanted() || !(await need.takes(body)) || !isWanted()) return false;
      }
      if (more.length) {
        queueMicrotask(() => this.#isWanted && this.#brings(more, drawn));
        return true;
      }
      return this.#goesLive(() => drawn(wasHere));
    };
    this.#arrival.start(need.file, { here, cleared: () => redraw(() => this.its.cleared()) });
  }

  async #goesLive(drawn: () => void): Promise<boolean> {
    const how = await this.#show();
    if (how === "live" && this.frame) drawn();
    if (how === "no answer") this.#saysNoAnswer();
    return how !== "gone";
  }

  #saysNoAnswer() {
    if (this.#opens) this.#opens.hidden = true;
    this.#arrival.says("No answer.", () => this.#start());
  }

  async #show(): Promise<Ended> {
    if (this.frame || !this.#isWanted) return "live";
    const frame = el("iframe", { title: this.title });
    frame.setAttribute("sandbox", "allow-scripts allow-forms");
    frame.referrerPolicy = "no-referrer";
    this.frame = frame;
    this.hasAnswered = false;
    const isLate = () => this.fails("no answer");
    const ended = new Promise<Ended>((ends) => (this.#ended = ends));
    this.#late = [setTimeout(isLate, SHOWS_WITHIN_MS)];
    const { address, leave } = this.its.frames.around.frame(this.page);
    this.#leaves = leave;
    const at = await address;
    if (this.frame !== frame) return ended;
    if (!at) {
      this.fails();
      return ended;
    }
    frame.src = at + this.hash();
    if (this.#isViewed) {
      frame.onload = () => this.#late.push(setTimeout(() => !this.hasAnswered && isLate(), ANSWERS_WITHIN_MS));
      this.stage.append(frame);
      return ended;
    }
    this.#ends("live");
    const goesIn = () => {
      if (this.frame !== frame) return;
      this.stage.replaceChildren(frame);
      this.fit();
    };
    if (this.needs().length) redraw(goesIn);
    else goesIn();
    return ended;
  }

  protected drawn() {
    if (!this.#isViewed) return;
    this.el.classList.add("live");
    this.#ends("live");
  }

  #ends(how: Ended) {
    this.#late.forEach(clearTimeout);
    this.#late = [];
    this.#ended?.(how);
    this.#ended = null;
  }

  protected fails(how: Ended = "gone") {
    this.el.classList.remove("live");
    this.frame?.remove();
    this.frame = null;
    this.#leaves?.();
    this.#leaves = null;
    this.hasAnswered = false;
    this.#ends(how);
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
    if (this.#hasLeft) return this.#saysNoAnswer();
    this.#hasLeft = true;
    this.#start();
  }

  get #isOnlyANote() {
    return !this.#opens && !this.runs;
  }

  #rests(say = this.#isOnlyANote ? CANT_RUN : undefined) {
    if (this.#opens) this.#opens.hidden = this.#startsItself;
    if (say && this.#isViewed) this.#arrival.line.replaceChildren(el("span", { class: "note" }, say));
    if (!this.#isViewed) this.stage.replaceChildren(el("p", { class: "still" }, say ?? this.words()), this.#arrival.line);
  }

  fit() {
    if (!this.its.isWhole) this.stage.style.height = this.#isOnlyANote ? "auto" : `${this.height()}px`;
  }

  protected post(message: object, moves: Transferable[] = []) {
    this.frame?.contentWindow?.postMessage({ jsonrpc: "2.0", ...message }, "*", moves);
  }
}
