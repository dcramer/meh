import type { AppFrames } from "./app-frame.ts";
import { drawWholePage, nameOf } from "./cards.ts";
import { el, iconButton } from "./dom.ts";
import type { ShownPage } from "./items.ts";
import type { Send } from "./markdown-view.ts";
import type { Block, BlockRef } from "./proto.ts";

export class WholePage {
  readonly el = el("section", { class: "whole-page", hidden: true });
  #send: Send;
  #frames: AppFrames;
  #changed: () => void;
  #from: Element | null = null;

  constructor(send: Send, frames: AppFrames, changed: () => void) {
    this.#send = send;
    this.#frames = frames;
    this.#changed = changed;
  }

  get isOpen(): boolean {
    return !this.el.hidden;
  }

  open(block: ShownPage | Extract<Block, { type: "app" }>, ref: BlockRef) {
    if (!this.isOpen) this.#from = document.activeElement;
    this.#frames.release(this.el);
    const close = iconButton("remove", "Close", () => this.close());
    const bar = el(
      "div",
      { class: "viewer-bar" },
      el("p", { class: "viewer-name" }, nameOf(block)),
      block.type === "resource" && iconButton("save", "Save", () => this.#send({ call: "saveBlock", block: ref })),
      close,
    );
    this.el.setAttribute("aria-label", nameOf(block));
    this.el.replaceChildren(bar, drawWholePage(block, ref, { send: this.#send, frames: this.#frames }));
    this.el.hidden = false;
    this.#changed();
    close.focus({ preventScroll: true });
  }

  close() {
    if (!this.isOpen) return;
    this.#frames.release(this.el);
    this.el.hidden = true;
    this.el.replaceChildren();
    this.#changed();
    if (this.#from instanceof HTMLElement && this.#from.isConnected) this.#from.focus({ preventScroll: true });
  }
}
