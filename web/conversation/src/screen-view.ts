import { address, cardThatOpens } from "./cards.ts";
import { el, patch } from "./dom.ts";
import { TALLEST_IN_WORK_PX, Tiles } from "./gallery.ts";
import { type ItemView, type ViewContext, row } from "./item-view.ts";
import type { Item, ItemOf } from "./items.ts";

export class ScreenView implements ItemView {
  readonly el: HTMLElement;
  #item: ItemOf<"screen">;
  #tiles: Tiles;
  #picture = el("img");
  #title = el("span", { class: "name" });
  #facts = el("span", { class: "facts" });
  #button: HTMLButtonElement;
  #said = el("p", { class: "used" });
  #closed: HTMLElement;

  constructor(item: ItemOf<"screen">, context: ViewContext) {
    this.#item = item;
    this.#tiles = new Tiles(context, undefined, TALLEST_IN_WORK_PX);
    this.#picture.alt = "";
    this.#picture.decoding = "async";
    this.#picture.onerror = () => { this.#picture.hidden = true; };
    const open = () => context.send({ call: "openScreen", screen: { by: this.#item.by, id: this.#item.id } });
    this.#button = cardThatOpens({ icon: "opens", act: open }, el("span", { class: "thumb" }, this.#picture), el("span", { class: "about" }, this.#title, this.#facts));
    this.#button.classList.add("screen");
    this.#closed = el("div", { class: "gallery" }, this.#said, this.#tiles.el, this.#tiles.cleared);
    this.el = row(item, this.#button, this.#closed);
    this.update(item);
  }

  update(item: Item) {
    this.#item = item as ItemOf<"screen">;
    const { title, about, isOpen } = this.#item;
    this.#button.hidden = !isOpen;
    this.#closed.hidden = isOpen;
    if (isOpen) this.#drawCard();
    else {
      patch(this.#said, ["Used ", el("span", { class: "name" }, title), ...(about ? [` · ${about}`] : [])]);
      this.#tiles.update(this.#item.picture ? [this.#item.picture] : []);
    }
  }

  #drawCard() {
    const { title, about, picture } = this.#item;
    const block = picture?.block;
    const from = block?.type === "image" ? address(block.mime, block.data) : "";
    if (from && this.#picture.getAttribute("src") !== from) {
      this.#picture.hidden = false;
      this.#picture.src = from;
    }
    this.#title.textContent = title;
    this.#button.setAttribute("aria-label", [title, "Live", about].filter(Boolean).join(", "));
    patch(this.#facts, [el("span", { class: "dot is-open" }), "Live", ...(about ? [` · ${about}`] : [])]);
  }
}
