import { onComputer } from "./remote-host.ts";
import { el, icon, patch } from "./dom.ts";
import { type ItemView, type ViewContext, drawParts } from "./item-view.ts";
import type { Item, ItemOf } from "./items.ts";
import { codeBlock, drawSaid } from "./markdown-view.ts";
import { open as opens } from "./motion.ts";
import { clockOn } from "./time.ts";
import * as words from "./formatters.ts";

export class SecretView implements ItemView {
  readonly el: HTMLElement;
  #context: ViewContext;
  #item: ItemOf<"secret">;
  #said = el("span");
  #button: HTMLButtonElement;
  #body = el("div");
  #details: HTMLElement | null = null;
  #drawn = "";

  constructor(item: ItemOf<"secret">, context: ViewContext) {
    this.#context = context;
    this.#item = item;
    this.#button = el("button", { class: "act", onclick: () => this.#toggle() }, this.#said, icon("opens"));
    this.#body.append(this.#button);
    this.el = el("div", { class: "entry line", key: item.key }, el("span", { class: "mark" }, icon("key")), this.#body);
    this.update(item);
  }

  update(item: Item) {
    this.#item = item as ItemOf<"secret">;
    this.#draw();
  }

  tick() {
    this.#draw();
  }

  get #key() {
    return `secret ${this.#item.id}`;
  }

  #toggle() {
    const { opened, keep } = this.#context;
    keep(this.#button, () => {
      if (!opened.delete(this.#key)) opened.add(this.#key);
      this.#draw();
      if (this.#details) opens(this.#details);
    });
  }

  #draw() {
    const item = this.#item;
    const { send, agent, names, opened } = this.#context;
    patch(this.#said, drawParts(words.secret(item, agent), send));
    const now = Date.now();
    const isKept = item.path !== null && item.gone === null && now < item.until!;
    const says = words.whereaboutsOf(item, onComputer(), names.devices[item.device ?? ""], isKept, (at) => clockOn(at, now));
    const isOpen = opened.has(this.#key);
    this.#button.setAttribute("aria-expanded", String(isOpen));
    const next = isOpen ? `${isKept} ${says}` : "";
    if (next === this.#drawn) return;
    this.#drawn = next;
    this.#details?.remove();
    this.#details = null;
    if (!isOpen) return;
    this.#details = el(
      "div",
      { class: "output kept" },
      el("p", { class: "why" }, ...drawSaid(item.why, send)),
      isKept && codeBlock(item.path!, "", send),
      says !== "" && el("p", { class: "when" }, says),
    );
    this.#body.append(this.#details);
  }
}
