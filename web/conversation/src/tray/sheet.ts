import { el, icon, setIcon } from "../dom.ts";
import { open } from "../motion.ts";

const FOLLOWS_AFTER_PX = 8;
const CLOSES_AFTER_PX = 60;

export interface Summary {
  mark: "wait" | "paused" | "failed";
  all: number;
  words: string;
  preview: string;
}

export class Sheet {
  readonly line: HTMLButtonElement;
  readonly away: HTMLButtonElement;
  readonly el: HTMLElement;
  #mark = el("span", { class: "mark" });
  #words = el("span", { class: "tray-summary" });
  #preview = el("span", { class: "tray-preview" });
  #title = el("h2");
  #now: HTMLButtonElement;
  #changed: () => void;

  constructor(list: HTMLElement, sendNow: () => void, closes: () => void, changed: () => void) {
    this.#changed = changed;
    this.line = el("button", { class: "tray-line", onclick: () => this.open() }, this.#mark, this.#words, this.#preview, icon("opens"));
    this.line.setAttribute("aria-haspopup", "dialog");
    this.line.setAttribute("aria-expanded", "false");
    this.away = el("button", { class: "tray-away", label: "Close", hidden: true, onclick: closes });
    this.#now = el("button", { class: "tray-now", hidden: true, onclick: sendNow });
    const head = el("header", {}, this.#title, this.#now);
    this.el = el("section", { class: "tray-sheet", label: "Queue", hidden: true }, head, list);
    this.el.setAttribute("role", "dialog");
    this.el.setAttribute("aria-modal", "true");
    this.el.tabIndex = -1;
    this.#pullsDown(head, closes);
  }

  get isOpen(): boolean {
    return !this.el.hidden;
  }

  open() {
    if (this.isOpen) return;
    this.#turn(true);
    open(this.el);
    this.el.focus({ preventScroll: true });
  }

  close() {
    if (!this.isOpen) return;
    const hadFocus = document.hasFocus() && this.el.contains(document.activeElement);
    this.#turn(false);
    if (hadFocus) this.line.focus({ preventScroll: true });
  }

  show({ mark, all, words, preview }: Summary) {
    setIcon(this.#mark, mark);
    this.#title.textContent = `${all} queued`;
    this.#words.textContent = words;
    this.#preview.textContent = preview;
  }

  offerToSend(label: string | false, isReady: boolean) {
    this.#now.hidden = !label;
    this.#now.disabled = !isReady;
    if (label) this.#now.textContent = label;
  }

  #turn(on: boolean) {
    this.el.hidden = this.away.hidden = !on;
    this.el.style.translate = "";
    this.line.setAttribute("aria-expanded", String(on));
    this.#changed();
  }

  #pullsDown(head: HTMLElement, closes: () => void) {
    let held: { pointer: number; y: number } | null = null;
    let by = 0;
    const settle = (event: PointerEvent) => {
      if (held?.pointer !== event.pointerId) return;
      held = null;
      const isFar = event.type === "pointerup" && by > CLOSES_AFTER_PX;
      by = 0;
      this.el.classList.remove("pulled");
      this.el.style.translate = "";
      if (isFar) closes();
    };
    head.addEventListener("pointerdown", ({ isPrimary, button, pointerId: pointer, clientY: y }) => {
      if (isPrimary && button === 0) held = { pointer, y };
    });
    head.addEventListener("pointermove", ({ pointerId, clientY }) => {
      if (held?.pointer !== pointerId) return;
      by = Math.max(0, clientY - held.y);
      if (!head.hasPointerCapture(pointerId)) {
        if (by < FOLLOWS_AFTER_PX) return;
        head.setPointerCapture(pointerId);
        this.el.classList.add("pulled");
      }
      this.el.style.translate = `0 ${by}px`;
    });
    head.addEventListener("pointerup", settle);
    head.addEventListener("pointercancel", settle);
  }
}
