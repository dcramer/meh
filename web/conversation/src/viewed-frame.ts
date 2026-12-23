import type { Around, Frame, Shows } from "./app-frame.ts";
import { TALLEST_IN_THREAD } from "./app-frame.ts";
import { Arrival, read } from "./arrival.ts";
import { type IconName, el, icon } from "./dom.ts";
import type { ShownModel } from "./items.ts";
import { redraw, whenBack } from "./missing.ts";
import { PictureView, tellDrawn } from "./picture.ts";
import type { Look } from "./proto.ts";

const LINGER_MS = 1000;
const ANSWERS_WITHIN_MS = 1000;

type Viewed = { page: string; opens: string; icon: IconName };
const VIEWED: Record<ShownModel["mime"], Viewed> = {
  "model/gltf-binary": { page: "model", opens: "Turn in 3D", icon: "turns" },
};

export type ViewerLook = { look: Look; name: string; isWhole: boolean };
export type FromViewer = { method: "meh/ready" } | { method: "meh/shown" };
export type ToViewer = { method: "meh/file"; file: ArrayBuffer };

type Viewer = { frame: HTMLIFrameElement; file: ArrayBuffer | null; shown(isShown: boolean): void };

export class ViewedFrame implements Frame {
  readonly el: HTMLElement;
  #around: Around;
  #block: ShownModel;
  #shows: Shows;
  #still: PictureView | null = null;
  #stage = el("div", { class: "stage" });
  #opens: HTMLButtonElement;
  #viewed: Viewed;
  #arrival: Arrival;
  #viewer: Viewer | null = null;
  #leaving: ReturnType<typeof setTimeout> | undefined;

  constructor(around: Around, block: ShownModel, shows: Shows) {
    this.#around = around;
    this.#block = block;
    this.#shows = shows;
    this.#viewed = VIEWED[block.mime];
    const { opens, icon: shape } = this.#viewed;
    this.#opens = el("button", { class: "opens-viewer", title: opens, label: `${opens}: ${shows.name}`, onclick: () => this.#start() }, el("span", {}, icon(shape)));
    const line = shows.line ?? el("p", { class: "viewer-line" });
    this.#arrival = new Arrival(line);
    this.el = el("div", { class: "frame viewed" }, this.#stage, this.#opens, !shows.line && line);
    if ("blob" in block.data) {
      const found = (trouble: string) => {
        if (trouble === "cleared") redraw(() => this.#shows.cleared());
        else if (trouble === "not now") whenBack(this.el, () => void still.bring());
      };
      const still = new PictureView(block, { alt: shows.name, waits: true, found });
      this.#still = still;
      this.#stage.append(still.el);
    }
    this.#rests();
    this.fit();
  }

  get #startsItself() {
    return !this.#still || !!this.#shows.isWhole;
  }

  #rests() {
    this.#opens.hidden = this.#startsItself;
  }

  owns(source: MessageEventSource | null): boolean {
    return source !== null && source === this.#viewer?.frame.contentWindow;
  }

  seen(visible: boolean) {
    clearTimeout(this.#leaving);
    if (!visible) this.#leaving = setTimeout(() => this.stop(), LINGER_MS);
    else if (this.#startsItself && !this.#viewer) this.#start();
  }

  #start() {
    const its = this.#still?.apart;
    const { data } = this.#block;
    if (!its) {
      if ("base64" in data) void this.#show(Uint8Array.from(atob(data.base64), (char) => char.charCodeAt(0)).buffer);
      return;
    }
    const hadFocus = document.activeElement === this.#opens;
    const began = performance.now();
    this.#opens.hidden = true;
    this.#arrival.start({ at: its.light, bytes: 0 }, {
      here: async (wasHere, isWanted) => {
        const file = await (await read(its.light))?.arrayBuffer();
        if (!file || !isWanted() || !(await this.#show(file))) return false;
        if (hadFocus) this.#viewer?.frame.focus({ preventScroll: true });
        tellDrawn({ what: "light", ms: performance.now() - began, wasHere });
        return true;
      },
      cleared: () => redraw(() => this.#shows.cleared()),
    });
  }

  #show(file: ArrayBuffer): Promise<boolean> {
    this.#ends();
    const from = this.#around.frames();
    if (!from) return Promise.resolve(false);
    const tells: ViewerLook = { look: this.#around.look, name: this.#shows.name, isWhole: this.#shows.isWhole ?? false };
    const frame = el("iframe", { title: this.#shows.name });
    frame.setAttribute("sandbox", "allow-scripts allow-forms");
    frame.referrerPolicy = "no-referrer";
    frame.src = `${from}${this.#viewed.page}#${encodeURIComponent(JSON.stringify(tells))}`;
    return new Promise((shown) => {
      const viewer = { frame, file, shown };
      this.#viewer = viewer;
      frame.onload = () => setTimeout(() => viewer.file && viewer === this.#viewer && this.#ends(), ANSWERS_WITHIN_MS);
      this.#stage.append(frame);
    });
  }

  receive(data: unknown) {
    const viewer = this.#viewer;
    const { method } = (data ?? {}) as Partial<FromViewer>;
    if (!viewer) return;
    if (method === "meh/ready" && viewer.file) {
      const { file } = viewer;
      viewer.file = null;
      viewer.frame.contentWindow!.postMessage({ method: "meh/file", file } satisfies ToViewer, "*", [file]);
    }
    if (method === "meh/shown") {
      this.el.classList.add("live");
      viewer.shown(true);
    }
  }

  #ends() {
    this.el.classList.remove("live");
    this.#viewer?.frame.remove();
    this.#viewer?.shown(false);
    this.#viewer = null;
  }

  fit() {
    if (!this.#shows.isWhole) this.#stage.style.height = `${TALLEST_IN_THREAD[this.#around.host.platform]}px`;
  }

  stop() {
    clearTimeout(this.#leaving);
    this.#arrival.stop();
    this.#ends();
    this.#rests();
  }

  changed() {
    this.#viewer?.frame.contentWindow?.postMessage({ method: "ui/notifications/host-context-changed", params: { look: this.#around.look } }, "*");
  }
}
