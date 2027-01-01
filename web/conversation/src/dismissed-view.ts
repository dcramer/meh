import { el, icon, patch } from "./dom.ts";
import { type ItemView, type ViewContext, drawParts } from "./item-view.ts";
import type { Item, ItemOf } from "./items.ts";
import { MarkdownView } from "./markdown-view.ts";
import { open as opens } from "./motion.ts";
import * as words from "./formatters.ts";

export class DismissedView implements ItemView {
  readonly el: HTMLElement;
  #context: ViewContext;
  #item: ItemOf<"question">;
  #said = el("span");
  #button: HTMLButtonElement;
  #whole: MarkdownView;

  constructor(item: ItemOf<"question">, context: ViewContext) {
    this.#context = context;
    this.#item = item;
    this.#whole = new MarkdownView(context.send, {}, undefined, undefined, context.mermaid);
    this.#whole.el.classList.add("whole-question");
    this.#button = el("button", { class: "act", onclick: () => this.#toggle() }, this.#said, icon("opens"));
    this.el = el("div", { class: "entry line", key: item.key }, el("span", { class: "mark" }, icon("note")), el("div", {}, this.#button, this.#whole.el));
    this.update(item);
  }

  update(item: Item) {
    this.#item = item as ItemOf<"question">;
    patch(this.#said, drawParts(words.dismissed(this.#item.question), this.#context.send));
    this.#whole.update(words.wholeQuestion(this.#item));
    this.#draw();
  }

  get #key() {
    return `dismissed ${this.#item.id}`;
  }

  #toggle() {
    const { opened, keep } = this.#context;
    keep(this.#button, () => {
      if (!opened.delete(this.#key)) opened.add(this.#key);
      this.#draw();
      if (!this.#whole.el.hidden) opens(this.#whole.el);
    });
  }

  #draw() {
    const isOpen = this.#context.opened.has(this.#key);
    this.#button.setAttribute("aria-expanded", String(isOpen));
    this.#whole.el.hidden = !isOpen;
  }
}
