import { NOT_LOADED } from "./cards.ts";
import { el } from "./dom.ts";
import type { ItemView, ViewContext } from "./item-view.ts";
import type { ItemOf } from "./items.ts";

export class AwayView implements ItemView {
  readonly el: HTMLElement;
  #context: ViewContext;
  #seq: number;
  #said = el("div");

  constructor(item: ItemOf<"away">, context: ViewContext) {
    this.#context = context;
    this.#seq = item.seq;
    this.el = el("div", { class: "entry line", key: item.key }, el("span"), this.#said);
    this.#bring();
  }

  update() {}

  #bring() {
    this.#said.replaceChildren(el("span", { class: "on-its-way" }, "Loading."));
    this.#context.wholeTurns.bring(this.#seq, (came) => {
      if (!came && this.el.isConnected) this.#context.keep(this.el, () => this.#failed());
    });
  }

  #failed() {
    const again = el("button", { class: "link", onclick: () => this.#bring() }, "Try again");
    this.#said.replaceChildren(`${NOT_LOADED} `, again);
  }
}
