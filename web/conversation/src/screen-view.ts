import { cardThatOpens } from "./cards/card.ts";
import { el, patch } from "./dom.ts";
import { TALLEST_IN_WORK_PX, Tiles } from "./gallery.ts";
import { type ItemView, type ViewContext, row } from "./item-view.ts";
import type { Item, ItemOf } from "./items.ts";
import { PictureView } from "./image-loader.ts";

export class ScreenView implements ItemView {
  readonly el: HTMLElement;
  #item: ItemOf<"screen">;
  #tiles: Tiles;
  #thumb = el("span", { class: "thumb" });
  #pictured = "";
  #title = el("span", { class: "name" });
  #facts = el("span", { class: "facts" });
  #button: HTMLElement;
  #openButton: HTMLButtonElement;
  #said = el("p", { class: "used" });
  #closed: HTMLElement;

  constructor(item: ItemOf<"screen">, context: ViewContext) {
    this.#item = item;
    this.#tiles = new Tiles(context, undefined, TALLEST_IN_WORK_PX);
    const open = (inTab?: boolean) => context.send({ call: "openScreen", screen: { by: this.#item.by, id: this.#item.id }, ...(inTab && { inTab: true }) });
    this.#button = cardThatOpens({ icon: "opens", act: open, canTab: true }, context.hasPanel, item.title, this.#thumb, el("span", { class: "about" }, this.#title, this.#facts));
    this.#openButton = this.#button instanceof HTMLButtonElement ? this.#button : this.#button.querySelector<HTMLButtonElement>(".card-open")!;
    this.#button.classList.add("screen");
    this.#closed = el("div", { class: "gallery" }, this.#said, this.#tiles.el, this.#tiles.line);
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
    if (picture && this.#pictured !== picture.key) {
      this.#pictured = picture.key;
      this.#thumb.replaceChildren(new PictureView(picture.block, { waits: true }).el);
    }
    this.#title.textContent = title;
    this.#openButton.setAttribute("aria-label", [title, "Live", about].filter(Boolean).join(", "));
    patch(this.#facts, [el("span", { class: "dot is-open" }), "Live", ...(about ? [` · ${about}`] : [])]);
  }
}
