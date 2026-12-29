import { el, setIcon } from "../dom.ts";
import type { Reason } from "../formatters.ts";

export class ReasonLine {
  readonly el: HTMLElement;
  #mark = el("span", { class: "mark" });
  #what = el("span");
  #next = document.createTextNode("");

  constructor() {
    this.el = el("div", { class: "tray-reason", hidden: true }, this.#mark, el("p", {}, this.#what, " ", this.#next));
    this.el.setAttribute("aria-live", "polite");
  }

  show(reason: Reason | null) {
    this.el.hidden = reason === null;
    if (!reason) return;
    setIcon(this.#mark, reason.isTrying ? "running" : "unplug");
    const what = `${reason.what}.`;
    if (this.#what.textContent !== what) this.#what.textContent = what;
    if (this.#next.data !== reason.next) this.#next.data = reason.next;
  }
}
