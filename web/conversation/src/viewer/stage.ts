import { type IconName, el, icon, iconButton, name } from "../dom.ts";
import { nameOf } from "../gallery.ts";
import type { Picture } from "../items.ts";
import { type Send, copyButton } from "../markdown-view.ts";
import { drawCleared, drawNotNow } from "../missing.ts";
import { bringOriginal, leaveOriginal } from "../original.ts";
import { PictureView, tellDrawn } from "../picture.ts";
import type { Comes } from "../proto.ts";
import * as words from "../words.ts";
import { Hands } from "./hands.ts";
import { Ring } from "./ring.ts";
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
  #ring = new Ring();
  #host: HTMLElement;
  #send: Send;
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

  constructor(host: HTMLElement, send: Send, does: Does) {
    this.#host = host;
    this.#send = send;
    this.#does = does;
    this.#hands = new Hands(this.el, {
      isWhole: () => isWhole(this.#zoom),
      press: (on, at) => {
        if (on.closest(".pic")) this.#closer(at);
        else if (!on.closest("p")) does.closes?.();
      },
      pressTwice: (on, at) => on.closest(".pic") && this.#closer(at),
      move: (by) => this.#see({ ...this.#zoom, x: this.#zoom.x + by.x, y: this.#zoom.y + by.y }, false),
      pinchBegins: () => (this.#pinched = this.#zoom),
      pinch: (by, around, moved) => this.#pinch(by, around, moved),
      swipe: (across) => this.#slide(false, this.#pictures[this.#at - Math.sign(across)] ? across : across * PULLS_BACK),
      pull: (down) => does.closes && this.#pull(down),
      letGo: ({ go, closes }) => {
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

  show(pictures: Picture[], at: number) {
    this.#pictures = [...pictures];
    this.#cells.clear();
    this.#track.replaceChildren();
    this.strip.fill(this.#pictures);
    this.#before.hidden = this.#after.hidden = this.#pictures.length === 1;
    this.#at = at;
    this.#show(false);
  }

  clear() {
    this.#cells.clear();
    this.#track.replaceChildren();
    this.strip.fill([]);
    this.#hands.forget();
    this.#pull(0);
    this.line.replaceChildren();
    leaveOriginal(this.#send);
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
    const view = new PictureView(picture.block, { alt: nameOf(picture), resized });
    cell.append(view.el);
    this.#cells.set(i, { el: cell, view });
    this.#track.append(cell);
  }

  #bringOriginal(again = false) {
    const cell = this.#cells.get(this.#at)!;
    const { apart, isOriginal } = cell.view;
    this.line.replaceChildren();
    if (!apart || isOriginal) return leaveOriginal(this.#send);
    const began = performance.now();
    let wasHere = true;
    const isOpen = () => this.#cells.get(this.#at) === cell;
    bringOriginal(this.#send, apart, again, (comes) => {
      if (!isOpen()) return;
      if (comes.is !== "here") {
        wasHere = false;
        return this.#says(comes);
      }
      void cell.view.becomesOriginal().then((isThere) => {
        if (!isOpen()) return;
        if (!isThere) return this.#says({ is: "failed" });
        this.line.replaceChildren();
        leaveOriginal(this.#send);
        tellDrawn({ what: "original", ms: performance.now() - began, wasHere });
      });
    });
  }

  #says(comes: Exclude<Comes, { is: "here" }>) {
    const again = () => this.#bringOriginal(true);
    switch (comes.is) {
      case "coming":
        this.#ring.shows(comes.part, comes.words);
        if (this.#ring.el.parentElement !== this.line) this.line.replaceChildren(this.#ring.el);
        return;
      case "stalled":
        return this.line.replaceChildren(`Stalled at ${comes.words}. `, el("button", { class: "link", onclick: again }, "Try again"));
      case "failed":
        return this.line.replaceChildren(...drawNotNow(again));
      case "cleared": {
        const { picture } = this;
        this.line.replaceChildren();
        this.#cells.get(this.#at)!.el.replaceChildren(drawCleared(words.pictures([picture], nameOf(picture)), "noPicture"));
        this.#see(WHOLE, false);
      }
    }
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
    name(this.#size, isAll ? "Real size" : "Fit");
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

export function copyAndSave(send: Send, stage: Stage): HTMLElement[] {
  const block = () => stage.picture.ref;
  return [copyButton(() => send({ call: "copyBlock", block: block() })), iconButton("save", "Save", () => send({ call: "saveBlock", block: block() }))];
}

function again(kind: IconName, label: string, act: () => void): HTMLButtonElement {
  return el("button", { class: "icon-button", title: label, label, onclick: act }, icon(kind));
}
