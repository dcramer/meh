import { el, icon } from "./dom.ts";
import type { Finding } from "./proto.ts";

const EDITS = /^(?:[acvxyz]|Arrow.*|Backspace|Delete|Home|End|Insert)$/i;
const HELD = /^(?:Control|Meta|Shift|Alt|CapsLock)$/;
const IS_MAC = /^Mac/.test(navigator.platform);

interface Does {
  types(words: string): void;
  steps(older: boolean): void;
  closes(): void;
  searchesThreads(words: string): void;
  presses(key: { key: string; ctrl: boolean; meta: boolean; alt: boolean; shift: boolean }): void;
}

export class FindBar {
  readonly el: HTMLElement;
  #does: Does;
  #field = el("input", { class: "find-field", label: "Find in this thread" });
  #count = el("span", { class: "find-count" });
  #note = el("p", { class: "find-note", hidden: true });
  #steps: HTMLButtonElement[];

  constructor(does: Does) {
    this.#does = does;
    this.#field.placeholder = "Find in this thread";
    this.#field.spellcheck = false;
    this.#field.autocomplete = "off";
    this.#count.setAttribute("role", "status");
    this.#steps = [
      el("button", { class: "icon-button", label: "Older match", title: "Older match", onclick: () => does.steps(true) }, icon("older")),
      el("button", { class: "icon-button", label: "Newer match", title: "Newer match", onclick: () => does.steps(false) }, icon("newer")),
    ];
    const everywhere = el("button", { class: "find-everywhere", title: "Search all threads", onclick: () => does.searchesThreads(this.#field.value) }, "All threads");
    const close = el("button", { class: "icon-button", label: "Close", title: "Close", onclick: () => does.closes() }, icon("close"));
    this.el = el("div", { class: "find", hidden: true }, el("div", { class: "find-row" }, icon("search"), this.#field, this.#count, ...this.#steps, everywhere, close), this.#note);
    this.el.setAttribute("role", "search");
    this.#field.addEventListener("input", () => does.types(this.#field.value));
    this.el.addEventListener("keydown", (event) => this.#key(event));
  }

  open() {
    this.el.hidden = false;
    this.#field.focus();
    this.#field.select();
  }

  close() {
    this.el.hidden = true;
  }

  clear() {
    this.#field.value = "";
  }

  get words(): string {
    return this.#field.value;
  }

  show({ says, can_step: canStep, note }: Finding) {
    this.#count.textContent = says;
    for (const button of this.#steps) button.disabled = !canStep;
    this.#note.textContent = note ?? "";
    this.#note.hidden = !note;
  }

  #key(event: KeyboardEvent) {
    const { key, ctrlKey: ctrl, metaKey: meta, altKey: alt, shiftKey: shift } = event;
    if (event.isComposing) return;
    const isMain = !alt && (IS_MAC ? meta && !ctrl : ctrl && !meta);
    const isPlain = !ctrl && !meta && !alt;
    const isTyping = event.target === this.#field;
    const act = (does: () => void) => {
      event.preventDefault();
      event.stopPropagation();
      does();
    };
    if (isPlain && key === "Escape") return act(() => event.repeat || this.#does.closes());
    if (isPlain && isTyping && key === "Enter") return act(() => this.#does.steps(!shift));
    if (isPlain && isTyping && !shift && /^Arrow(?:Up|Down)$/.test(key)) return act(() => this.#does.steps(key === "ArrowUp"));
    if (isMain && !shift && key.toLowerCase() === "f") return act(() => this.open());
    if (isMain && key.toLowerCase() === "g") return act(() => this.#does.steps(!shift));
    if (isMain && !shift && key.toLowerCase() === "k") return act(() => this.#does.searchesThreads(this.words));
    if (isMain && !EDITS.test(key) && !HELD.test(key)) act(() => this.#does.presses({ key, ctrl, meta, alt, shift }));
  }
}
