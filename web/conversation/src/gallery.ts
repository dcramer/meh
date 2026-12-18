import { NOT_LOADED, address } from "./cards.ts";
import { el, patch } from "./dom.ts";
import { type ItemView, type ViewContext, drawParts, row } from "./item-view.ts";
import type { Item, ItemOf, Picture } from "./items.ts";
import * as words from "./words.ts";

const MOST_TILES = 4;
const TALLEST_PX = 240;
const GAP_PX = 6;
const NARROWEST = 0.45;
const WIDEST = 3;
const UNKNOWN = 4 / 3;

export class GalleryView implements ItemView {
  readonly el: HTMLElement;
  #context: ViewContext;
  #tiles: Tiles;
  #caption = el("figcaption");

  constructor(item: ItemOf<"gallery">, context: ViewContext) {
    this.#context = context;
    this.#tiles = new Tiles(context);
    this.el = row(item, el("figure", { class: "gallery" }, this.#tiles.el, this.#caption));
    this.update(item);
  }

  update(item: Item) {
    const { pictures } = item as ItemOf<"gallery">;
    this.#tiles.update(pictures);
    const [only, ...more] = pictures;
    const name = only && !more.length ? nameOf(only) : "";
    const from = only && !more.length && name ? words.source(only.by) : null;
    const parts = name ? [name, ...(from ? [" from ", from] : [])] : words.gallery(pictures);
    patch(this.#caption, drawParts(parts, this.#context.send));
  }
}

export class Tiles {
  readonly el = el("div", { class: "tiles" });
  #context: ViewContext;
  #drawn = new Map<string, { el: HTMLButtonElement; from: string }>();
  #more = el("span", { class: "more-pictures" });
  #pictures: Picture[] = [];

  constructor(context: ViewContext) {
    this.#context = context;
  }

  update(pictures: Picture[]) {
    this.#pictures = pictures;
    const shown = pictures.slice(0, MOST_TILES);
    this.el.className = `tiles ${pictures.length === 1 ? "one" : "several"}`;
    const across = shown.reduce((sum, picture) => sum + shapeInRow(picture), 0);
    const gaps = GAP_PX * (shown.length - 1);
    this.el.style.width = pictures.length === 1 ? "" : `min(var(--row), ${Math.round(across * TALLEST_PX + gaps)}px)`;
    this.el.style.setProperty("--tall", `round(down, min(${TALLEST_PX}px, (var(--row) - ${gaps}px) / ${across}), 1px)`);
    shown.forEach((picture, i) => {
      const from = src(picture);
      let tile = this.#drawn.get(picture.key);
      if (tile?.from !== from) {
        const next = { el: this.#tile(picture, from), from };
        tile?.el.replaceWith(next.el);
        this.#drawn.set(picture.key, (tile = next));
      }
      if (this.el.children[i] !== tile.el) this.el.insertBefore(tile.el, this.el.children[i] ?? null);
      shape(tile.el, picture, pictures.length === 1);
    });
    const left = pictures.length - MOST_TILES;
    if (left <= 0) return;
    this.#more.textContent = `+${left}`;
    this.el.lastElementChild!.append(this.#more);
  }

  #tile(picture: Picture, from: string): HTMLButtonElement {
    const name = nameOf(picture);
    const image = el("img");
    image.alt = name;
    image.decoding = "async";
    image.loading = "lazy";
    const tile = el("button", { class: "tile", label: name ? `Look at ${name}` : "Look at this image", onclick: () => {
      const at = this.#pictures.findIndex((one) => one.key === picture.key);
      this.#context.look(this.#pictures, at, tile);
    } }, image);
    image.onload = () => tile.classList.add("there");
    image.onerror = () => image.replaceWith(el("span", { class: "still" }, NOT_LOADED));
    image.src = from;
    return tile;
  }
}

const sizeOf = ({ block }: Picture) => (block.type === "image" ? block.size : undefined);

function shapeInRow(picture: Picture): number {
  const size = sizeOf(picture);
  return size ? Math.min(WIDEST, Math.max(NARROWEST, size.width / size.height)) : UNKNOWN;
}

function shape(tile: HTMLElement, picture: Picture, alone: boolean) {
  const size = sizeOf(picture);
  tile.classList.toggle("unsized", alone && !size);
  tile.style.flexGrow = alone ? "" : String(shapeInRow(picture));
  tile.style.aspectRatio = alone && size ? `${size.width} / ${size.height}` : "";
  tile.style.width = alone && size ? `${Math.min(size.width, (TALLEST_PX * size.width) / size.height)}px` : "";
}

export function src({ block }: Picture): string {
  return block.type === "image" || block.type === "resource" ? address(block.mime, block.data) : "";
}

export function nameOf({ block }: Picture): string {
  if (block.type === "image") return block.name ?? "";
  return block.type === "resource" ? (block.uri.split(/[?#]/)[0]!.split("/").pop() ?? "") : "";
}
