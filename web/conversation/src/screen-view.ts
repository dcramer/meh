import { NOT_LOADED, address, cardThatOpens } from "./cards.ts";
import { el, patch } from "./dom.ts";
import { type ItemView, type ViewContext, row } from "./item-view.ts";
import type { Item, ItemOf } from "./items.ts";

export class ScreenView implements ItemView {
  readonly el: HTMLElement;
  #item: ItemOf<"screen">;
  #picture = el("img");
  #thumb = el("span", { class: "thumb" }, this.#picture);
  #title = el("span", { class: "name" });
  #facts = el("span", { class: "facts" });
  #button: HTMLButtonElement;

  constructor(item: ItemOf<"screen">, context: ViewContext) {
    this.#item = item;
    this.#picture.alt = "";
    this.#picture.decoding = "async";
    this.#picture.onerror = () => {
      this.#picture.hidden = true;
      this.#button.title = NOT_LOADED;
    };
    const open = () => {
      const { by, id, isOpen, picture } = this.#item;
      if (isOpen) context.send({ call: "openScreen", screen: { by, id } });
      else if (picture) context.look([picture], 0, this.#button);
    };
    this.#button = cardThatOpens({ icon: "opens", act: open }, this.#thumb, el("span", { class: "about" }, this.#title, this.#facts));
    this.#button.classList.add("screen");
    this.el = row(item, this.#button);
    this.update(item);
  }

  update(item: Item) {
    this.#item = item as ItemOf<"screen">;
    const { title, about, picture, isOpen } = this.#item;
    const block = picture?.block;
    const from = block?.type === "image" ? address(block.mime, block.data) : "";
    if (from && this.#picture.getAttribute("src") !== from) {
      this.#picture.hidden = false;
      this.#picture.src = from;
    }
    this.#title.textContent = title;
    const state = isOpen === null ? [] : isOpen ? [el("span", { class: "dot is-open" }), "Live"] : ["Closed"];
    this.#button.setAttribute("aria-label", [title, isOpen === null ? "" : isOpen ? "Live" : "Closed", about].filter(Boolean).join(", "));
    patch(this.#facts, [...state, ...(about ? [`${state.length ? " · " : ""}${about}`] : [])]);
  }
}
