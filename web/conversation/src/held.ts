import type { Held } from "./proto.ts";
import { el, icon } from "./dom.ts";
import type { Send } from "./markdown-view.ts";
import { arrive } from "./motion.ts";
import { dot } from "./subthread-row.ts";
import { held as say } from "./words.ts";

export class HeldLine {
  readonly el: HTMLElement;
  #what = el("span");
  #next = el("p");
  #limit: HTMLButtonElement;
  #turnOn: HTMLButtonElement;
  #acts: HTMLElement;
  #mark = el("span", { class: "mark" });
  #by: Held["by"] | null = null;

  constructor(send: Send) {
    this.#limit = el("button", { class: "button", onclick: () => send({ call: "changeLimit" }) }, "Change limit");
    this.#turnOn = el("button", { class: "button", onclick: () => send({ call: "turnOn" }) });
    this.#acts = el("div", { class: "acts" }, this.#limit);
    this.el = el("div", { class: "entry line held", hidden: true }, this.#mark, el("div", {}, el("p", { class: "held-by" }, this.#what, " ", this.#turnOn), this.#next, this.#acts));
  }

  update(held: Held | null, news: boolean, hasSettings: boolean): string {
    const isNew = held !== null && this.el.hidden;
    this.el.hidden = held === null;
    if (!held) return "";
    const { what, next } = say(held);
    if (this.#what.textContent !== what) this.#what.textContent = what;
    if (this.#next.textContent !== next) this.#next.textContent = next;
    if (this.#by !== held.by) this.#mark.replaceChildren(held.by === "agent_off" ? dot("needs-you", "Needs you") : icon("wait"));
    this.#by = held.by;
    this.el.classList.toggle("agent-off", held.by === "agent_off");
    this.#limit.hidden = !hasSettings || held.by !== "limit";
    const undoneWith = held.by === "agent_off" ? held.undone_with : null;
    this.#turnOn.hidden = !hasSettings || !undoneWith;
    this.#turnOn.textContent = undoneWith;
    this.#acts.hidden = this.#limit.hidden;
    if (isNew && news) arrive(this.el);
    return `${what}. ${next}`.trim();
  }
}
