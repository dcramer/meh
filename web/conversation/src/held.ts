import type { Held } from "./proto.ts";
import { el, icon, ring } from "./dom.ts";
import type { Send } from "./markdown-view.ts";
import { arrive } from "./motion.ts";
import { held as say } from "./words.ts";

const TURNS = 0.3;

export class HeldLine {
  readonly el: HTMLElement;
  #ring = ring();
  #clock = icon("wait");
  #what = el("p", { class: "held-by" });
  #next = el("p");
  #anyway: HTMLButtonElement;
  #now: HTMLButtonElement;
  #limit: HTMLButtonElement;
  #acts: HTMLElement;

  constructor(send: Send) {
    this.#anyway = el("button", { class: "button", title: "The update waits for this one too", onclick: () => send({ call: "startAnyway" }) }, "Start anyway");
    this.#now = el("button", { class: "button", onclick: () => send({ call: "updateNow" }) }, "Update now");
    this.#limit = el("button", { class: "button", onclick: () => send({ call: "changeLimit" }) }, "Change limit");
    this.#acts = el("div", { class: "acts" }, this.#now, this.#anyway, this.#limit);
    const mark = el("span", { class: "mark" }, this.#ring.el, this.#clock);
    this.el = el("div", { class: "entry line held", hidden: true }, mark, el("div", {}, this.#what, this.#next, this.#acts));
  }

  update(held: Held | null, news: boolean, hasSettings: boolean): string {
    const isNew = held !== null && this.el.hidden;
    this.el.hidden = held === null;
    if (!held) return "";
    const { what, next } = say(held, Date.now());
    if (this.#what.textContent !== what) this.#what.textContent = what;
    if (this.#next.textContent !== next) this.#next.textContent = next;
    this.#anyway.hidden = held.by !== "update" || !held.can_start_anyway;
    this.#now.hidden = !hasSettings || held.by !== "update";
    this.#limit.hidden = !hasSettings || held.by !== "limit";
    this.#acts.hidden = this.#anyway.hidden && this.#now.hidden && this.#limit.hidden;
    const isMoving = held.by === "update" || held.by === "updating";
    this.#ring.el.toggleAttribute("hidden", !isMoving);
    this.#clock.toggleAttribute("hidden", isMoving);
    this.#ring.el.classList.toggle("turns", held.by === "updating");
    if (held.by === "update") this.#ring.fill((held.of - held.left) / held.of);
    if (held.by === "updating") this.#ring.fill(TURNS);
    if (isNew && news) arrive(this.el);
    return `${what}. ${next}`;
  }
}
