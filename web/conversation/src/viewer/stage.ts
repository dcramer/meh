import { Arrival } from "../media-loader.ts";
import { type IconName, el, icon, iconButton, name } from "../dom.ts";
import { nameOf } from "../gallery.ts";
import type { Picture } from "../items.ts";
import { type Send, copyButton } from "../markdown-view.ts";
import { drawCleared } from "../media-store.ts";
import { PictureView, tellDrawn } from "../image-loader.ts";
import * as words from "../formatters.ts";
import { Hands } from "./gestures.ts";
import { Strip } from "./strip.ts";
import { type Point, WHOLE, type Zoom, isWhole, within, zoomed } from "./zoom.ts";

const ZOOM_STEP = 1.5;
const MOST_ZOOM = 8;
const NEARLY_WHOLE = 1.01;
const MIDDLE: Point = { x: 0, y: 0 };
const MOST_WHEEL_PX = 120;
const ZOOM_PER_WHEEL_PX = 0.002;
const ZOOM_PER_PINCHED_PX = 0.01;
const GONE_WHEN_PULLED_PX = 240;
const PULLS_BACK = 0.3;

type Does = { shows?(picture: Picture): void; closes?(): void };

export class Stage {
  readonly strip = new Strip((to) => this.#go(to));
  readonly line = el("p", { class: "viewer-line" });
  #arrival = new Arrival(this.line);
  #host: HTMLElement;
  #does: Does;
  #pictures: Picture[] = [];
  #at = 0;
  #zoom = WHOLE;
  #pinched = WHOLE;
  #cells = new Map<number, { el: HTMLElement; view: PictureView }>();
  #track = el("div", { class: "viewer-track" });
  #before = again("left", "Previous image", () => this.#go(this.#at - 1));
  #after = again("right", "Next image", () => this.#go(this.#at + 1));
  readonly el = el("div", { class: "viewer-stage" }, this.#track, this.#before, this.#after);
  #smaller = again("smaller", "Zoom out", () => this.#scale(1 / ZOOM_STEP));
  #larger = again("larger", "Zoom in", () => this.#scale(ZOOM_STEP));
  #size = el("button", { class: "viewer-size", onclick: () => this.#see(isWhole(this.#zoom) ? zoomed(WHOLE, 1 / this.#whole, MIDDLE) : WHOLE) });
  readonly zoom = el("div", { class: "viewer-zoom" }, this.#smaller, this.#size, this.#larger);
  #hands: Hands;
  #annotating = false;

  constructor(host: HTMLElement, does: Does) {
    this.#host = host;
    this.#does = does;
    this.#hands = new Hands(this.el, {
      isWhole: () => isWhole(this.#zoom),
      press: (on, at) => {
        if (this.#annotating) return;
        if (on.closest(".pic")) this.#closer(at);
        else if (!on.closest("p")) does.closes?.();
      },
      pressTwice: (on, at) => !this.#annotating && on.closest(".pic") && this.#closer(at),
      move: (by) => {
        if (this.#annotating) return;
        this.#see({ ...this.#zoom, x: this.#zoom.x + by.x, y: this.#zoom.y + by.y }, false);
      },
      pinchBegins: () => (this.#pinched = this.#zoom),
      pinch: (by, around, moved) => !this.#annotating && this.#pinch(by, around, moved),
      swipe: (across) => !this.#annotating && this.#slide(false, this.#pictures[this.#at - Math.sign(across)] ? across : across * PULLS_BACK),
      pull: (down) => !this.#annotating && does.closes && this.#pull(down),
      letGo: ({ go, closes }) => {
        if (this.#annotating) return;
        if (closes && does.closes) return does.closes();
        this.#pull(0);
        if (go && this.#pictures[this.#at + go]) this.#go(this.#at + go);
        else this.#slide(true);
      },
    });
    this.el.addEventListener("wheel", (event) => this.#wheel(event), { passive: false });
    this.#pinchOnAMac();
    new ResizeObserver(() => this.#cells.size && this.#see(this.#zoom, false)).observe(this.el);
  }

  get picture(): Picture {
    return this.#pictures[this.#at]!;
  }

  get pictures(): readonly Picture[] {
    return this.#pictures;
  }

  get at(): number {
    return this.#at;
  }

  setAnnotating(on: boolean) {
    this.#annotating = on;
    this.el.classList.toggle("annotating", on);
    if (on) this.#hands.forget();
  }

  currentImage(): HTMLImageElement | null {
    const cell = this.#cells.get(this.#at);
    if (!cell) return null;
    return cell.view.el.querySelector<HTMLImageElement>("img:not(.blur)") ?? cell.view.el.querySelector<HTMLImageElement>("img");
  }

  go(to: number) {
    this.#go(to);
  }

  show(pictures: Picture[], at: number) {
    this.#pictures = [...pictures];
    this.#cells.clear();
    this.#track.replaceChildren();
    this.strip.fill(this.#pictures);
    this.#before.hidden = this.#after.hidden = this.#pictures.length === 1;
    this.#at = at;
    this.#show(false);
  }

  replaceCurrent(picture: Picture) {
    if (!this.#pictures[this.#at]) return;
    const saved = this.#zoom;
    this.#pictures[this.#at] = picture;
    const existing = this.#cells.get(this.#at);
    if (!existing) {
      this.#draw(this.#at);
      this.#see(saved, false);
      return;
    }
    const resized = () => existing === this.#cells.get(this.#at) && this.#see(this.#zoom, false);
    const view = new PictureView(picture.block, { alt: nameOf(picture), path: picture.path, resized });
    existing.view = view;
    existing.el.replaceChildren(view.el);
    this.#see(saved, false);
  }

  clear() {
    this.#cells.clear();
    this.#track.replaceChildren();
    this.strip.fill([]);
    this.#hands.forget();
    this.#pull(0);
    this.#arrival.stop();
  }

  key(key: string): boolean {
    if (key === "ArrowLeft") this.#go(this.#at - 1);
    else if (key === "ArrowRight") this.#go(this.#at + 1);
    else if (key === "+" || key === "=") this.#scale(ZOOM_STEP);
    else if (key === "-") this.#scale(1 / ZOOM_STEP);
    else if (key === "0") this.#see(WHOLE);
    else return false;
    return true;
  }

  #go(to: number) {
    if (to === this.#at || !this.#pictures[to]) return;
    const isNext = Math.abs(to - this.#at) === 1;
    this.#see(WHOLE, false);
    this.#at = to;
    this.#show(isNext);
  }

  #show(slides: boolean) {
    const at = this.#at;
    const picture = this.#pictures[at]!;
    for (const [i, cell] of this.#cells) {
      if (Math.abs(i - at) <= 1) continue;
      cell.el.remove();
      this.#cells.delete(i);
    }
    for (const i of [at, at + 1, at - 1]) if (this.#pictures[i] && !this.#cells.has(i)) this.#draw(i);
    for (const [i, cell] of this.#cells) cell.el.inert = i !== at;
    this.#slide(slides);
    this.#see(WHOLE, false);
    this.strip.choose(at);
    this.#before.disabled = at === 0;
    this.#after.disabled = at === this.#pictures.length - 1;
    this.#does.shows?.(picture);
    this.#bringOriginal();
  }

  #draw(i: number) {
    const picture = this.#pictures[i]!;
    const cell = el("div", { class: "viewer-cell" });
    cell.style.left = `${i * 100}%`;
    const resized = () => cell === this.#cells.get(this.#at)?.el && this.#see(this.#zoom, false);
    const view = new PictureView(picture.block, { alt: nameOf(picture), path: picture.path, resized });
    cell.append(view.el);
    this.#cells.set(i, { el: cell, view });
    this.#track.append(cell);
  }

  #bringOriginal() {
    const cell = this.#cells.get(this.#at)!;
    const { apart, isOriginal } = cell.view;
    if (!apart || isOriginal) return this.#arrival.stop();
    const began = performance.now();
    this.#arrival.start({ at: apart.original, bytes: apart.bytes }, {
      here: async (wasHere) => {
        const isThere = await cell.view.becomesOriginal();
        if (isThere) tellDrawn({ what: "original", ms: performance.now() - began, wasHere });
        return isThere;
      },
      cleared: () => {
        const { picture } = this;
        cell.el.replaceChildren(drawCleared(words.pictures([picture], nameOf(picture)), "noPicture"));
        this.#see(WHOLE, false);
      },
    });
  }

  get #image(): { el: HTMLElement; width: number; height: number } | null {
    const view = this.#cells.get(this.#at)?.view;
    return view?.natural && view.el.isConnected ? { el: view.el, ...view.natural } : null;
  }

  get #whole(): number {
    const image = this.#image;
    return image ? image.el.offsetWidth / image.width : 1;
  }

  #slide(eases: boolean, across = 0) {
    this.#track.classList.toggle("eases", eases);
    this.#track.style.translate = `calc(${-100 * this.#at}% + ${across}px) var(--pulled, 0px)`;
  }

  #pull(down: number) {
    this.#track.classList.toggle("eases", !down);
    this.#host.style.setProperty("--pulled", `${down}px`);
    this.#host.style.setProperty("--there", String(Math.max(0, 1 - down / GONE_WHEN_PULLED_PX)));
  }

  #closer(at: Point) {
    this.#see(isWhole(this.#zoom) ? zoomed(WHOLE, Math.max(ZOOM_STEP, 1 / this.#whole), at) : WHOLE);
  }

  #scale(by: number, at = MIDDLE, eases = true) {
    if (!this.#image) return;
    const to = Math.min(MOST_ZOOM / this.#whole, this.#zoom.by * by);
    const isBack = by < 1 && to < NEARLY_WHOLE;
    this.#see(!isBack ? zoomed(this.#zoom, to, at) : WHOLE, eases);
  }

  #pinch(by: number, around: Point, moved: Point) {
    if (!this.#image) return;
    const { by: to, x, y } = zoomed(this.#pinched, Math.min(MOST_ZOOM / this.#whole, this.#pinched.by * by), around);
    this.#pinched = { by: to, x: x + moved.x, y: y + moved.y };
    this.#see(to < NEARLY_WHOLE ? WHOLE : this.#pinched, false);
  }

  #see(zoom: Zoom, eases = true) {
    const image = this.#image?.el;
    this.#zoom = image ? within(zoom, { width: image.offsetWidth, height: image.offsetHeight }, { width: this.el.clientWidth, height: this.el.clientHeight }) : WHOLE;
    const { by, x, y } = this.#zoom;
    const isAll = isWhole(this.#zoom);
    const whole = this.#whole;
    if (image) {
      image.classList.toggle("eases", eases);
      image.style.setProperty("--by", String(by));
      image.style.transform = isAll ? "" : `translate(${x}px, ${y}px) scale(${by})`;
    }
    this.el.classList.toggle("zoomed", !isAll);
    this.#smaller.disabled = isAll;
    this.#larger.disabled = !image || whole * by >= MOST_ZOOM;
    this.#size.disabled = !image || (isAll && whole === 1);
    this.#size.textContent = image ? `${Math.round(whole * by * 100)}%` : "";
    name(this.#size, isAll ? "Actual size" : "Fit");
  }

  #wheel(event: WheelEvent) {
    event.preventDefault();
    const { deltaX, deltaY, deltaMode, ctrlKey: isPinched } = event;
    const px = deltaMode === WheelEvent.DOM_DELTA_PIXEL ? 1 : MOST_WHEEL_PX / 3;
    if (Math.abs(deltaX) > Math.abs(deltaY)) return this.#see({ ...this.#zoom, x: this.#zoom.x - deltaX * px }, false);
    const down = Math.max(-MOST_WHEEL_PX, Math.min(MOST_WHEEL_PX, deltaY * px));
    this.#scale(Math.exp(-down * (isPinched ? ZOOM_PER_PINCHED_PX : ZOOM_PER_WHEEL_PX)), this.#hands.place(event), false);
  }

  #pinchOnAMac() {
    let before = 1;
    this.el.addEventListener("gesturestart", (event) => {
      event.preventDefault();
      before = 1;
      if (!this.#hands.areDown) this.#pinched = this.#zoom;
    });
    this.el.addEventListener("gesturechange", (event) => {
      event.preventDefault();
      if (this.#hands.areDown) return;
      const pinch = event as MouseEvent & { scale: number };
      this.#pinch(pinch.scale / before, this.#hands.place(pinch), MIDDLE);
      before = pinch.scale;
    });
  }
}

export function copyAndSave(send: Send, stage: Stage, sourceOf: () => string | undefined = () => undefined): [HTMLButtonElement, HTMLButtonElement] {
  return [
    copyButton(() => {
      const source = sourceOf();
      if (source !== undefined) return send({ call: "copy", text: source });
      const { path, ref } = stage.picture;
      send(path ? { call: "copyFile", path } : { call: "copyBlock", block: ref });
    }),
    iconButton("save", "Save", () => {
      const { path, ref } = stage.picture;
      send(path ? { call: "saveFile", path } : { call: "saveBlock", block: ref });
    }),
  ];
}

function again(kind: IconName, label: string, act: () => void): HTMLButtonElement {
  return el("button", { class: "icon-button", title: label, label, onclick: act }, icon(kind));
}
