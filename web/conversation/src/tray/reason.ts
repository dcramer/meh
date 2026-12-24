import { el, setIcon } from "../dom.ts";
import type { Reason } from "../words.ts";

export class ReasonLine {
  readonly el: HTMLElement;
  #mark = el("span", { class: "mark" });
  #what = el("p");
  #next = el("p");

  constructor() {
    this.el = el("div", { class: "tray-reason", hidden: true }, this.#mark, el("div", {}, this.#what, this.#next));
    this.el.setAttribute("aria-live", "polite");
  }

  show(reason: Reason | null) {
    this.el.hidden = reason === null;
    if (!reason) return;
    setIcon(this.#mark, reason.isTrying ? "running" : "unplug");
    if (this.#what.textContent !== reason.what) this.#what.textContent = reason.what;
    if (this.#next.textContent !== reason.next) this.#next.textContent = reason.next;
  }
}
