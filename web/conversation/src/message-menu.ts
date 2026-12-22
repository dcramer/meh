import { el, icon } from "./dom.ts";
import type { Send } from "./markdown-view.ts";
import { type MessageView, messageAt } from "./message-view.ts";
import { open } from "./motion.ts";

const HAS_ITS_OWN_MENU = "a, img, input, textarea";
const COPIED_MS = 700;
const FROM_THE_EDGE = 8;

export class MessageMenu {
  readonly el = el("div", { class: "menu", hidden: true });
  #send: Send;
  #changed: () => void;
  #hasMouse: () => boolean;
  #hadSelection = false;
  #closing: ReturnType<typeof setTimeout> | undefined;

  constructor(send: Send, changed: () => void, hasMouse: () => boolean) {
    this.#send = send;
    this.#hasMouse = hasMouse;
    this.#changed = changed;
    this.el.setAttribute("role", "menu");
    document.addEventListener("pointerdown", ({ target }) => {
      this.#hadSelection = !getSelection()?.isCollapsed;
      if (!this.el.contains(target as Node)) this.close();
    }, { capture: true, passive: true });
    document.addEventListener("contextmenu", (event) => this.#asked(event));
    document.addEventListener("scroll", () => this.close(), { capture: true, passive: true });
    window.addEventListener("resize", () => this.close());
    window.addEventListener("blur", () => this.close());
  }

  get isOpen(): boolean {
    return !this.el.hidden;
  }

  close() {
    clearTimeout(this.#closing);
    if (!this.isOpen) return;
    this.el.hidden = true;
    this.#changed();
  }

  #asked(event: MouseEvent) {
    const at = event.target as Element;
    if (this.el.contains(at)) return event.preventDefault();
    if (this.#hadSelection || at.closest(HAS_ITS_OWN_MENU)) return;
    const message = messageAt(at);
    if (message?.said || this.#hasMouse()) event.preventDefault();
    if (!message?.said) return this.close();
    getSelection()?.removeAllRanges();
    this.#show(message, event.clientX, event.clientY);
  }

  #show(message: MessageView, x: number, y: number) {
    const copy = el("button", { onclick: () => this.#copy(message, copy) }, icon("copy"), "Copy message");
    copy.setAttribute("role", "menuitem");
    this.el.replaceChildren(copy, el("div", { class: "when" }, message.when));
    this.el.hidden = false;
    const { offsetWidth, offsetHeight } = this.el;
    this.el.style.left = `${Math.max(FROM_THE_EDGE, Math.min(x, innerWidth - offsetWidth - FROM_THE_EDGE))}px`;
    this.el.style.top = `${Math.max(FROM_THE_EDGE, Math.min(y, innerHeight - offsetHeight - FROM_THE_EDGE))}px`;
    open(this.el);
    copy.focus({ preventScroll: true });
    this.#changed();
  }

  #copy(message: MessageView, button: HTMLButtonElement) {
    this.#send({ call: "copy", text: message.said });
    button.replaceChildren(icon("done"), "Copied");
    clearTimeout(this.#closing);
    this.#closing = setTimeout(() => this.close(), COPIED_MS);
  }
}
