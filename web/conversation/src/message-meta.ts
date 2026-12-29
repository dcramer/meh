import { el } from "./dom.ts";
import { type Send, copyButton } from "./markdown-view.ts";
import { clock, fully } from "./time.ts";

export class Stamp {
  readonly el: HTMLElement;
  #time = el("time");
  #copy: HTMLButtonElement;
  #said = "";

  constructor(send: Send) {
    this.#copy = copyButton(() => send({ call: "copy", text: this.#said }), "Copy message");
    this.el = el("div", { class: "stamp" }, this.#time, this.#copy);
  }

  show(at: number, said: string) {
    this.#said = said;
    this.#copy.hidden = !said;
    this.#time.textContent = clock(at);
    this.#time.title = fully(at);
  }
}
