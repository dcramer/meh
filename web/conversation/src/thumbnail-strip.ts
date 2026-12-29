import { el } from "./dom.ts";
import { MOST_TILES, nameOf, src } from "./gallery.ts";
import type { ViewContext } from "./item-view.ts";
import type { Picture } from "./items.ts";
import { redraw, whenBack } from "./media-store.ts";
import { PictureView, type Trouble, isPictureCleared } from "./image-loader.ts";

export class Glimpses {
  readonly el = el("div", { class: "glimpses", hidden: true });
  #context: ViewContext;
  #pictures: Picture[] = [];
  #drawn = new Map<string, { el: HTMLElement; from: string }>();
  #more = el("span", { class: "took" });

  constructor(context: ViewContext) {
    this.#context = context;
  }

  get #here(): Picture[] {
    return this.#pictures.filter(({ block }) => !isPictureCleared(block));
  }

  show(pictures: Picture[]) {
    this.#pictures = pictures;
    const here = this.#here;
    const latest = here.slice(-MOST_TILES);
    this.el.hidden = !latest.length;
    const drawn = new Map(latest.map((picture) => {
      const from = src(picture);
      const known = this.#drawn.get(picture.key);
      return [picture.key, known?.from === from ? known : { el: this.#glimpse(picture), from }];
    }));
    this.#drawn = drawn;
    this.#more.textContent = here.length > latest.length ? `+${here.length - latest.length}` : "";
    const next = [...[...drawn.values()].map((one) => one.el), ...(this.#more.textContent ? [this.#more] : [])];
    if (next.length !== this.el.children.length || next.some((node, i) => this.el.children[i] !== node)) this.el.replaceChildren(...next);
  }

  #glimpse(picture: Picture): HTMLButtonElement {
    const name = nameOf(picture);
    const found = (trouble: Trouble) => {
      if (this.#drawn.get(picture.key)?.el !== glimpse) return;
      if (trouble === "cleared") redraw(() => this.show(this.#pictures));
      else if (trouble === "not now") whenBack(glimpse, () => void view.bring());
    };
    const view = new PictureView(picture.block, { waits: true, found });
    const glimpse: HTMLButtonElement = el("button", { class: "tile", label: name ? `Look at ${name}` : "Look at this image", onclick: () => {
      const here = this.#here;
      this.#context.look(here, here.findIndex(({ key }) => key === picture.key), glimpse);
    } }, view.el);
    return glimpse;
  }
}
