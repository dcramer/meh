import { el } from "../dom.ts";
import { open } from "../motion.ts";

const FOLLOWS_AFTER_PX = 8;
const CLOSES_AFTER_PX = 60;

export class Drawer {
  readonly away: HTMLButtonElement;
  readonly el: HTMLElement;
  #opener: HTMLButtonElement;
  #changed: () => void;

  constructor(label: string, opener: HTMLButtonElement, head: HTMLElement, body: HTMLElement, closes: () => void, changed: () => void) {
    this.#opener = opener;
    this.#changed = changed;
    opener.setAttribute("aria-haspopup", "dialog");
    opener.setAttribute("aria-expanded", "false");
    this.away = el("button", { class: "tray-away", label: "Close", hidden: true, onclick: closes });
    this.el = el("section", { class: "tray-sheet", label, hidden: true }, head, body);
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
    if (hadFocus) this.#opener.focus({ preventScroll: true });
  }

  #turn(on: boolean) {
    this.el.hidden = this.away.hidden = !on;
    this.el.style.translate = "";
    this.#opener.setAttribute("aria-expanded", String(on));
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
