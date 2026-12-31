import { el, isNewTab } from "../dom.ts";
import type { FrameOf } from "../proto.ts";
import { FrameAnnotator } from "../replies/frame-pick.ts";
import { sourceFromIts } from "../replies/targets.ts";
import type { Component, Files, Its } from "./component.ts";
import { type Need, TALLEST_IN_THREAD, Framed, fileOf } from "./iframe-card.ts";
import { keyOf } from "./iframe-registry.ts";

const HEIGHT = { least: 40, first: 240, most: 2000 };
const HIDES_AT_LEAST = 80;

class HtmlFrame extends Framed {
  protected title = "Preview";
  protected readonly what = "original";
  protected readonly page: FrameOf;
  #needs: Need[];
  #cover: HTMLButtonElement;
  #annotator: FrameAnnotator;

  constructor(block: Files, its: Its) {
    super(its, { isViewed: false, preview: null });
    this.page = { is: "card", at: its.ref };
    const file = fileOf(block.data, block.mark);
    this.#needs = file ? [{ file }] : [];
    this.#cover = el("button", { class: "cover", hidden: true, onclick: (event) => its.frames.around.openWhole(its.ref, isNewTab(event)) });
    this.#cover.tabIndex = -1;
    this.#cover.setAttribute("aria-hidden", "true");
    this.el.append(this.#cover);
    this.#annotator = new FrameAnnotator(
      {
        el: this.el,
        stage: this.stage,
        send: its.send,
        source: sourceFromIts(its),
        frameElement: () => this.frame,
        postToFrame: (message) => this.post(message),
      },
      "html",
    );
  }

  protected override hash(): string {
    return `#${encodeURIComponent(JSON.stringify(this.its.frames.around.look))}`;
  }

  protected needs(): Need[] {
    return this.#needs;
  }

  protected words(): string {
    return "";
  }

  protected saysGoodbye(): boolean {
    return false;
  }

  protected override fails(...how: Parameters<Framed["fails"]>) {
    this.#annotator.reset();
    super.fails(...how);
  }

  protected receive(data: unknown) {
    if (this.#annotator.acceptResponse(data)) return;
    const { method, params } = (data ?? {}) as { method?: unknown; params?: { height?: unknown; isUsed?: unknown } };
    const { frames, isWhole, ref } = this.its;
    const height = params?.height;
    if (method !== "ui/notifications/size-changed" || typeof height !== "number" || !Number.isFinite(height) || isWhole) return;
    if (params!.isUsed === true) frames.unfolded.add(keyOf(ref));
    frames.heights.set(keyOf(ref), Math.min(Math.max(Math.ceil(height), HEIGHT.least), HEIGHT.most));
    this.fit();
  }

  protected height(): number {
    const { frames, more, ref } = this.its;
    const { platform } = frames.around.host;
    const most = TALLEST_IN_THREAD[platform];
    const its = frames.heights.get(keyOf(ref));
    const tall = its ?? HEIGHT.first;
    const isTall = tall >= most + HIDES_AT_LEAST;
    const isCut = isTall && !frames.unfolded.has(keyOf(ref));
    this.el.classList.toggle("cut", isCut);
    this.#cover.hidden = !isCut;
    if (this.frame) {
      this.frame.inert = isCut;
      this.frame.style.height = isCut || !its ? `${tall}px` : "";
    }
    if (more) {
      more.hidden = !isTall || platform !== "desktop";
      more.textContent = isCut ? "Show all" : "Show less";
    }
    return isCut ? most : tall;
  }

  changed() {
    this.post({ method: "ui/notifications/host-context-changed", params: { look: this.its.frames.around.look } });
  }
}

export const html: Component<Files> = {
  has: () => "more",
  draws: (block, its) => its.frames.show(new HtmlFrame(block, its)),
};
