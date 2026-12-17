import type { Held } from "./bridge.ts";
import { el, ring } from "./dom.ts";
import { arrive } from "./motion.ts";
import { held as say } from "./words.ts";

export class HeldLine {
  readonly el: HTMLElement;
  #ring = ring();
  #said = el("div");

  constructor() {
    this.el = el("div", { class: "entry line held", hidden: true }, el("span", { class: "mark" }, this.#ring.el), this.#said);
  }

  update(held: Held | null, news: boolean) {
    const isNew = held !== null && this.el.hidden;
    this.el.hidden = held === null;
    if (!held) return;
    this.#said.textContent = say(held, Date.now());
    this.#ring.fill(held.of ? (held.of - held.left) / held.of : 1);
    if (isNew && news) arrive(this.el);
  }
}
