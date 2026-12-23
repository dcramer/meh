import { address } from "./cards.ts";
import { el, icon, patch } from "./dom.ts";
import { type ItemView, type ViewContext, drawParts, row } from "./item-view.ts";
import type { Item, ItemOf, Picture } from "./items.ts";
import { drawNotNow, redraw } from "./missing.ts";
import { PictureView, type Trouble, apart, findsIfCleared, isPictureCleared } from "./picture.ts";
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
    this.el = row(item, el("figure", { class: "gallery" }, this.#tiles.el, this.#caption));
    this.update(item);
  }

  update(item: Item) {
    this.#tiles.update((item as ItemOf<"gallery">).pictures);
  }

  #describe() {
    const { notNow, cleared, here } = this.#tiles;
    if (notNow) return this.#caption.replaceChildren(...notNow);
    const [only, ...more] = here;
    const name = only && !more.length ? nameOf(only) : "";
    const from = only && !more.length && name ? words.source(only.by) : null;
    const parts = name ? [name, ...(from ? [" from ", from] : [])] : words.gallery(here);
    const between = cleared && parts.length ? " · " : "";
    patch(this.#caption, drawParts([...parts, ...(cleared ? [between + cleared] : [])], this.#context.send));
  }
}

type Tile = { el: HTMLElement; view: PictureView | null; from: string };

export class Tiles {
  readonly el = el("div", { class: "tiles" });
  readonly line = el("p", { class: "not-now" });
  #context: ViewContext;
  #changed: () => void;
  #tallest: number;
  #drawn = new Map<string, Tile>();
  #failing = new Set<string>();
  #lookedFor = new Set<string>();
  #notNow: (Node | string)[] | null = null;
  #more = el("span", { class: "more-pictures" });
  #pictures: Picture[] = [];

  constructor(context: ViewContext, changed = () => {}, tallest = TALLEST_PX) {
    this.#context = context;
    this.#tallest = tallest;
    this.el.style.setProperty("--tallest", `${tallest}px`);
    this.#changed = changed;
  }

  get here(): Picture[] {
    return this.#pictures.filter(({ block }) => !isPictureCleared(block));
  }

  get notNow(): (Node | string)[] | null {
    return this.#notNow;
  }

  get cleared(): string {
    const gone = this.#pictures.filter(({ block }) => isPictureCleared(block));
    return gone.length ? `${words.pictures(gone, nameOf(gone[0]!))} cleared` : "";
  }

  update(pictures: Picture[]) {
    this.#pictures = pictures;
    this.#draw(pictures);
    if (!this.#failing.size) this.#notNow = null;
    else this.#notNow ??= drawNotNow(() => this.#tryAgain());
    const says = this.#notNow ?? (this.cleared ? [this.cleared] : []);
    this.line.hidden = !says.length;
    this.line.replaceChildren(...says);
    this.#changed();
    if (this.cleared) void this.#findOthersCleared();
  }

  async #findOthersCleared() {
    const others = this.#pictures.slice(MOST_TILES).filter(({ key }) => !this.#lookedFor.has(key));
    for (const { key } of others) this.#lookedFor.add(key);
    const found = await Promise.all(others.map(({ block }) => findsIfCleared(block)));
    if (found.some(Boolean)) redraw(() => this.update(this.#pictures));
  }

  #tryAgain() {
    this.#lookedFor.clear();
    const failing = [...this.#failing];
    this.#failing.clear();
    this.#notNow = null;
    this.update(this.#pictures);
    for (const key of failing) void this.#drawn.get(key)?.view?.bring();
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
      this.#failing.delete(key);
    }
    const left = pictures.slice(MOST_TILES).filter(({ block }) => !isPictureCleared(block)).length;
    shown.forEach((picture, i) => {
      const hidesMore = i === MOST_TILES - 1 && left > 0;
      const from = !isPictureCleared(picture.block) ? src(picture) : hidesMore ? "the others" : "";
      let tile = this.#drawn.get(picture.key);
      if (tile?.from !== from) {
        const next = isPictureCleared(picture.block) ? this.#clearedTile(hidesMore, from) : this.#tile(picture, from);
        tile?.el.replaceWith(next.el);
        this.#failing.delete(picture.key);
        this.#drawn.set(picture.key, (tile = next));
      }
      if (this.el.children[i] !== tile.el) this.el.insertBefore(tile.el, this.el.children[i] ?? null);
      shape(tile, picture, pictures.length === 1, this.#tallest);
    });
    if (!left) return this.#more.remove();
    this.#more.textContent = `+${left}`;
    this.el.lastElementChild!.append(this.#more);
  }

  #clearedTile(hidesMore: boolean, from: string): Tile {
    if (!hidesMore) return { el: el("div", { class: "tile cleared" }, icon("noPicture")), view: null, from };
    const tile = el("button", { class: "tile cleared", label: "Look at the others", onclick: () => {
      const first = this.#pictures.slice(MOST_TILES).find(({ block }) => !isPictureCleared(block));
      if (first) this.#context.look(this.here, this.here.indexOf(first), tile);
    } });
    return { el: tile, view: null, from };
  }

  #tile(picture: Picture, from: string): Tile {
    const name = nameOf(picture);
    const found = (trouble: Trouble) => {
      if (this.#drawn.get(picture.key)?.view !== view || trouble === "no preview") return;
      if (trouble === "not now") this.#failing.add(picture.key);
      redraw(() => this.update(this.#pictures));
    };
    const resized = () => redraw(() => this.update(this.#pictures));
    const view = new PictureView(picture.block, { alt: name, waits: true, found, resized });
    const tile = el("button", { class: "tile", label: name ? `Look at ${name}` : "Look at this image", onclick: () => {
      const pictures = this.here;
      this.#context.look(pictures, pictures.findIndex((one) => one.key === picture.key), tile);
    } }, view.el);
    return { el: tile, view, from };
  }
}

const sizeOf = ({ block }: Picture) => (block.type === "image" || block.type === "resource" ? block.size : undefined);

function shapeInRow(picture: Picture): number {
  const size = sizeOf(picture);
  return size ? Math.min(WIDEST, Math.max(NARROWEST, size.width / size.height)) : UNKNOWN;
}

function shape({ el: tile, view }: Tile, picture: Picture, alone: boolean, tallest: number) {
  const size = view?.natural ?? sizeOf(picture);
  tile.classList.toggle("unsized", alone && !size);
  tile.style.flexGrow = alone ? "" : String(shapeInRow(picture));
  tile.style.aspectRatio = alone && size ? `${size.width} / ${size.height}` : "";
  tile.style.width = alone && size ? `${Math.min(size.width, (tallest * size.width) / size.height)}px` : "";
}

export function src({ block }: Picture): string {
  return apart(block)?.preview ?? (block.type === "image" || block.type === "resource" ? address(block.mime, block.data) : "");
}

export function nameOf({ block }: Picture): string {
  if (block.type === "image") return block.name ?? "";
  return block.type === "resource" ? (block.uri.split(/[?#]/)[0]!.split("/").pop() ?? "") : "";
}
