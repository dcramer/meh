import { el, icon } from "./dom.ts";
import type { Send } from "./markdown-view.ts";
import type { Id, Wait } from "./proto.ts";
import { waiting } from "./words.ts";

export class Waits {
  readonly el = el("div", { class: "waits", hidden: true });
  #send: Send;
  #drawn = new Map<Id, HTMLElement>();

  constructor(send: Send) {
    this.#send = send;
  }

  update(waits: readonly Wait[]) {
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
      const line = el("div", { class: "entry line" }, el("span", { class: "mark" }, icon("wait")), el("div", {}, waiting(wait, Date.now()), " ", cancel));
      this.#drawn.set(wait.id, line);
      this.el.append(line);
    }
    this.el.hidden = this.#drawn.size === 0;
  }
}
