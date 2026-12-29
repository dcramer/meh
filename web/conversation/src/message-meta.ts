import { el, iconButton } from "./dom.ts";
import { type Send, copyButton } from "./markdown-view.ts";
import { clock, fully } from "./time.ts";

export class Stamp {
  readonly el: HTMLElement;
  #time = el("time");
  #reply: HTMLButtonElement;
  #copy: HTMLButtonElement;
  #said = "";
  #onReply: (() => void) | null = null;

  constructor(send: Send) {
    this.#reply = iconButton("reply", "Reply", () => this.#onReply?.());
    this.#reply.classList.add("reply");
    this.#reply.hidden = true;
    this.#copy = copyButton(() => send({ call: "copy", text: this.#said }), "Copy message");
    this.el = el("div", { class: "stamp" }, this.#time, this.#reply, this.#copy);
  }

  show(at: number, said: string, onReply?: () => void) {
    this.#said = said;
    this.#onReply = onReply ?? null;
    this.#reply.hidden = !said || !onReply;
    this.#copy.hidden = !said;
    this.#time.textContent = clock(at);
    this.#time.title = fully(at);
  }
}
