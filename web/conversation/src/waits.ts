import { el, icon } from "./dom.ts";
import type { Send } from "./markdown-view.ts";
import type { Id, Wait, WakeUp } from "./proto.ts";
import { goesOn, waiting } from "./words.ts";

function lineOf(...said: (string | HTMLElement)[]): HTMLElement {
  return el("div", { class: "entry line" }, el("span", { class: "mark" }, icon("later")), el("div", {}, ...said));
}

export class Waits {
  readonly el = el("div", { class: "waits", hidden: true });
  #send: Send;
  #drawn = new Map<Id, HTMLElement>();
  #wakeUps = el("div");

  constructor(send: Send) {
    this.#send = send;
    this.el.append(this.#wakeUps);
  }

  update(waits: readonly Wait[], wakeUps: readonly WakeUp[]) {
    const ids = new Set(waits.map((wait) => wait.id));
    for (const [id, line] of this.#drawn) {
      if (ids.has(id)) continue;
      line.remove();
      this.#drawn.delete(id);
    }
    for (const wait of waits) {
      if (this.#drawn.has(wait.id)) continue;
      const cancel = el("button", { class: "link", title: `Stop waiting for ${wait.text}`, onclick: () => {
        this.#send({ call: "cancelWait", wait: wait.id });
        cancel.disabled = true;
        setTimeout(() => (cancel.disabled = false), 10_000);
      } }, "Cancel");
      const line = lineOf(waiting(wait, Date.now()), " ", cancel);
      this.#drawn.set(wait.id, line);
      this.#wakeUps.before(line);
    }
    this.#wakeUps.replaceChildren(...wakeUps.map((one) => lineOf(goesOn(one, Date.now()))));
    this.el.hidden = !waits.length && !wakeUps.length;
  }
}
