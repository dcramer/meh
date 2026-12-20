import type { Held } from "./proto.ts";
import { el, icon } from "./dom.ts";
import type { Send } from "./markdown-view.ts";
import { arrive } from "./motion.ts";
import { held as say } from "./words.ts";

export class HeldLine {
  readonly el: HTMLElement;
  #what = el("p", { class: "held-by" });
  #next = el("p");
  #limit: HTMLButtonElement;
  #acts: HTMLElement;

  constructor(send: Send) {
    this.#limit = el("button", { class: "button", onclick: () => send({ call: "changeLimit" }) }, "Change limit");
    this.#acts = el("div", { class: "acts" }, this.#limit);
    const mark = el("span", { class: "mark" }, icon("wait"));
    this.el = el("div", { class: "entry line held", hidden: true }, mark, el("div", {}, this.#what, this.#next, this.#acts));
  }

  update(held: Held | null, news: boolean, hasSettings: boolean): string {
    const isNew = held !== null && this.el.hidden;
    this.el.hidden = held === null;
    if (!held) return "";
    const { what, next } = say(held);
    if (this.#what.textContent !== what) this.#what.textContent = what;
    if (this.#next.textContent !== next) this.#next.textContent = next;
    this.#limit.hidden = !hasSettings || held.by !== "limit";
    this.#acts.hidden = this.#limit.hidden;
    if (isNew && news) arrive(this.el);
    return `${what}. ${next}`;
  }
}
