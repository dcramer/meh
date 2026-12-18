import type { Held } from "./bridge.ts";
import { el, icon, ring } from "./dom.ts";
import type { Send } from "./markdown-view.ts";
import { arrive } from "./motion.ts";
import { held as say } from "./words.ts";

export class HeldLine {
  readonly el: HTMLElement;
  #ring = ring();
  #clock = icon("wait");
  #said = el("span");
  #anyway: HTMLElement;
  #or = el("span", {}, ", or ");
  #now: HTMLButtonElement;
  #limit: HTMLButtonElement;

  constructor(send: Send) {
    const anyway = el("button", { class: "link", onclick: () => send({ call: "startAnyway" }) }, "Start anyway");
    this.#anyway = el("span", {}, anyway, " and the update waits for this too");
    this.#now = el("button", { class: "link", onclick: () => send({ call: "updateNow" }) }, "Update now");
    this.#limit = el("button", { class: "link", onclick: () => send({ call: "changeLimit" }) }, "Change limit");
    const mark = el("span", { class: "mark" }, this.#ring.el, this.#clock);
    this.el = el("div", { class: "entry line held", hidden: true }, mark, el("div", {}, this.#said, " ", this.#anyway, this.#or, this.#now, this.#limit));
  }

  update(held: Held | null, news: boolean, isDesktop: boolean) {
    const isNew = held !== null && this.el.hidden;
    this.el.hidden = held === null;
    if (!held) return;
    const update = held.by === "update" ? held : null;
    this.#said.textContent = say(held, Date.now());
    this.#now.hidden = !isDesktop || !update?.left;
    this.#anyway.hidden = !update?.can_start_anyway || !update.left;
    this.#or.hidden = this.#now.hidden || this.#anyway.hidden;
    this.#limit.hidden = !isDesktop || update !== null;
    this.#ring.el.toggleAttribute("hidden", !update);
    this.#clock.toggleAttribute("hidden", update !== null);
    if (update) this.#ring.fill(update.of ? (update.of - update.left) / update.of : 1);
    if (isNew && news) arrive(this.el);
  }
}
