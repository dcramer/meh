import type { Held } from "./bridge.ts";
import { el, ring } from "./dom.ts";
import type { Send } from "./markdown-view.ts";
import { arrive } from "./motion.ts";
import { held as say } from "./words.ts";

export class HeldLine {
  readonly el: HTMLElement;
  #ring = ring();
  #said = el("span");
  #anyway: HTMLElement;
  #or = el("span", {}, ", or ");
  #now: HTMLButtonElement;

  constructor(send: Send) {
    const anyway = el("button", { class: "link", onclick: () => send({ call: "startAnyway" }) }, "Start anyway");
    this.#anyway = el("span", {}, anyway, " and the update waits for this too");
    this.#now = el("button", { class: "link", onclick: () => send({ call: "updateNow" }) }, "Update now");
    this.el = el("div", { class: "entry line held", hidden: true }, el("span", { class: "mark" }, this.#ring.el), el("div", {}, this.#said, " ", this.#anyway, this.#or, this.#now));
  }

  update(held: Held | null, news: boolean, canUpdate: boolean) {
    const isNew = held !== null && this.el.hidden;
    this.el.hidden = held === null;
    if (!held) return;
    this.#said.textContent = say(held, Date.now());
    this.#now.hidden = !canUpdate || !held.left;
    this.#anyway.hidden = !held.can_start_anyway || !held.left;
    this.#or.hidden = this.#now.hidden || this.#anyway.hidden;
    this.#ring.fill(held.of ? (held.of - held.left) / held.of : 1);
    if (isNew && news) arrive(this.el);
  }
}
