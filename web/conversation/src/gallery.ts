import { address } from "./cards.ts";
import { el, patch } from "./dom.ts";
import { type ItemView, type ViewContext, drawParts, row } from "./item-view.ts";
import type { Item, ItemOf, Picture } from "./items.ts";
import { type Found, drawCleared, drawNotNow, isCleared, look } from "./missing.ts";
import * as words from "./words.ts";

export const MOST_TILES = 4;
const TALLEST_PX = 120;
export const TALLEST_IN_WORK_PX = 48;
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
    this.#tiles = new Tiles(context, () => this.#describe());
    this.el = row(item, el("figure", { class: "gallery" }, this.#tiles.el, this.#caption, this.#tiles.cleared));
    this.update(item);
  }

  update(item: Item) {
    this.#tiles.update((item as ItemOf<"gallery">).pictures);
  }

  #describe() {
    const pictures = this.#tiles.here;
    const [only, ...more] = pictures;
    const name = only && !more.length ? nameOf(only) : "";
    const from = only && !more.length && name ? words.source(only.by) : null;
    const parts = name ? [name, ...(from ? [" from ", from] : [])] : words.gallery(pictures);
    patch(this.#caption, drawParts(parts, this.#context.send));
  }
}

export class Tiles {
  readonly el = el("div", { class: "tiles" });
  readonly cleared = el("div");
  #context: ViewContext;
  #changed: () => void;
  #tallest: number;
  #drawn = new Map<string, { el: HTMLElement; from: string }>();
  #failing = new Set<string>();
  #notNow = el("p", { class: "not-now" });
  #more = el("span", { class: "more-pictures" });
  #pictures: Picture[] = [];

  constructor(context: ViewContext, changed = () => {}, tallest = TALLEST_PX) {
    this.#context = context;
    this.#tallest = tallest;
    this.el.style.setProperty("--tallest", `${tallest}px`);
    this.#changed = changed;
  }

  get here(): Picture[] {
    return this.#pictures.filter((picture) => !isCleared(src(picture)));
  }

  update(all: Picture[]) {
    this.#pictures = all;
    const pictures = this.here;
    const gone = all.filter((picture) => !pictures.includes(picture));
    this.el.hidden = !pictures.length;
    this.cleared.hidden = !gone.length;
    if (gone.length) patch(this.cleared, [drawCleared(words.pictures(gone, nameOf(gone[0]!)), "noPicture")]);
    this.#draw(pictures);
    this.#sayNotNow(pictures);
    this.#changed();
  }

  #sayNotNow(pictures: Picture[]) {
    const isAny = pictures.some(({ key }) => this.#failing.has(key));
    if (!isAny) return this.#notNow.remove();
    if (!this.#notNow.isConnected) this.#notNow.replaceChildren(...drawNotNow(() => this.#tryAgain()));
    if (pictures.length === 1 && this.#tallest === TALLEST_PX) this.el.firstElementChild!.append(this.#notNow);
    else this.el.after(this.#notNow);
  }

  #tryAgain() {
    for (const key of this.#failing) {
      this.#drawn.get(key)?.el.remove();
      this.#drawn.delete(key);
    }
    this.#failing.clear();
    this.update(this.#pictures);
  }

  #draw(pictures: Picture[]) {
    const shown = pictures.slice(0, MOST_TILES);
    this.el.className = `tiles ${pictures.length === 1 ? "one" : "several"}`;
    const across = shown.reduce((sum, picture) => sum + shapeInRow(picture), 0);
    const gaps = GAP_PX * (shown.length - 1);
    this.el.style.width = pictures.length === 1 ? "" : `min(var(--row), ${Math.round(across * this.#tallest + gaps)}px)`;
    this.el.style.setProperty("--tall", `round(down, min(${this.#tallest}px, (var(--row) - ${gaps}px) / ${across}), 1px)`);
    const keys = new Set(shown.map(({ key }) => key));
    for (const [key, tile] of this.#drawn) {
      if (keys.has(key)) continue;
      tile.el.remove();
      this.#drawn.delete(key);
    }
    shown.forEach((picture, i) => {
      const from = src(picture);
      let tile = this.#drawn.get(picture.key);
      if (tile?.from !== from) {
        const next = { el: this.#tile(picture, from), from };
        tile?.el.replaceWith(next.el);
        this.#drawn.set(picture.key, (tile = next));
      }
      if (this.el.children[i] !== tile.el) this.el.insertBefore(tile.el, this.el.children[i] ?? null);
      shape(tile.el, picture, pictures.length === 1, this.#tallest);
    });
    const left = pictures.length - MOST_TILES;
    if (left <= 0) return this.#more.remove();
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
      const pictures = this.here;
      this.#context.look(pictures, pictures.findIndex((one) => one.key === picture.key), tile);
    } }, image);
    image.onload = () => tile.classList.add("there");
    image.onerror = () => void look(from, (found) => this.#failed(picture.key, tile, from, found));
    image.src = from;
    return tile;
  }

  #failed(key: string, tile: HTMLElement, from: string, found: Found) {
    if (this.#drawn.get(key)?.el !== tile) return;
    if (found === "cleared") return this.update(this.#pictures);
    const still = el("div", { class: "tile" });
    tile.replaceWith(still);
    this.#drawn.set(key, { el: still, from });
    this.#failing.add(key);
    this.update(this.#pictures);
  }
}

const sizeOf = ({ block }: Picture) => (block.type === "image" ? block.size : undefined);

function shapeInRow(picture: Picture): number {
  const size = sizeOf(picture);
  return size ? Math.min(WIDEST, Math.max(NARROWEST, size.width / size.height)) : UNKNOWN;
}

function shape(tile: HTMLElement, picture: Picture, alone: boolean, tallest: number) {
  const size = sizeOf(picture);
  tile.classList.toggle("unsized", alone && !size);
  tile.style.flexGrow = alone ? "" : String(shapeInRow(picture));
  tile.style.aspectRatio = alone && size ? `${size.width} / ${size.height}` : "";
  tile.style.width = alone && size ? `${Math.min(size.width, (tallest * size.width) / size.height)}px` : "";
}

export function src({ block }: Picture): string {
  return block.type === "image" || block.type === "resource" ? address(block.mime, block.data) : "";
}

export function nameOf({ block }: Picture): string {
  if (block.type === "image") return block.name ?? "";
  return block.type === "resource" ? (block.uri.split(/[?#]/)[0]!.split("/").pop() ?? "") : "";
}
