import { el } from "./dom.ts";
import { MOST_TILES, nameOf, src } from "./gallery.ts";
import type { ViewContext } from "./item-view.ts";
import type { Picture } from "./items.ts";
import { isCleared, look, whenBack } from "./missing.ts";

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
    return this.#pictures.filter((picture) => !isCleared(src(picture)));
  }

  show(pictures: Picture[]) {
    this.#pictures = pictures;
    const here = this.#here;
    const latest = here.slice(-MOST_TILES);
    this.el.hidden = !latest.length;
    const drawn = new Map(latest.map((picture) => {
      const from = src(picture);
      const known = this.#drawn.get(picture.key);
      return [picture.key, known?.from === from ? known : { el: this.#glimpse(picture, from), from }];
    }));
    this.#drawn = drawn;
    this.#more.textContent = here.length > latest.length ? `+${here.length - latest.length}` : "";
    const next = [...[...drawn.values()].map((one) => one.el), ...(this.#more.textContent ? [this.#more] : [])];
    if (next.length !== this.el.children.length || next.some((node, i) => this.el.children[i] !== node)) this.el.replaceChildren(...next);
  }

  #glimpse(picture: Picture, from: string): HTMLButtonElement {
    const name = nameOf(picture);
    const image = el("img");
    image.alt = "";
    image.decoding = "async";
    const glimpse = el("button", { class: "tile", label: name ? `Look at ${name}` : "Look at this image", onclick: () => {
      const here = this.#here;
      this.#context.look(here, here.findIndex(({ key }) => key === picture.key), glimpse);
    } }, image);
    image.onerror = () => void look(from, (found) => {
      if (this.#drawn.get(picture.key)?.el !== glimpse) return;
      if (found === "cleared") return this.show(this.#pictures);
      whenBack(glimpse, () => {
        this.#drawn.delete(picture.key);
        this.show(this.#pictures);
      });
    });
    image.src = from;
    return glimpse;
  }
}
