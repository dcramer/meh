import { type IconName, el, icon, iconButton, name } from "./dom.ts";
import { nameOf, src } from "./gallery.ts";
import type { Picture } from "./items.ts";
import { type Send, copyButton } from "./markdown-view.ts";
import { drawCleared, drawNotNow, look } from "./missing.ts";
import { Hands } from "./viewer/hands.ts";
import { Strip } from "./viewer/strip.ts";
import { type Point, WHOLE, type Zoom, isWhole, within, zoomed } from "./viewer/zoom.ts";
import * as words from "./words.ts";

const ZOOM_STEP = 1.5;
const MOST_ZOOM = 8;
const NEARLY_WHOLE = 1.01;
const MIDDLE: Point = { x: 0, y: 0 };
const MOST_WHEEL_PX = 120;
const ZOOM_PER_WHEEL_PX = 0.002;
const ZOOM_PER_PINCHED_PX = 0.01;
const GONE_WHEN_PULLED_PX = 240;
const PULLS_BACK = 0.3;

export class Viewer {
  readonly el = el("dialog", { class: "viewer", label: "Image" });
  #pictures: Picture[] = [];
  #at = 0;
  #zoom = WHOLE;
  #pinched = WHOLE;
  #cells = new Map<number, HTMLElement>();
  #track = el("div", { class: "viewer-track" });
  #before = again("left", "Previous image", () => this.#go(this.#at - 1));
  #after = again("right", "Next image", () => this.#go(this.#at + 1));
  #stage = el("div", { class: "viewer-stage" }, this.#track, this.#before, this.#after);
  #strip = new Strip((to) => this.#go(to));
  #name = el("p", { class: "viewer-name" });
  #smaller = again("smaller", "Zoom out", () => this.#scale(1 / ZOOM_STEP));
  #larger = again("larger", "Zoom in", () => this.#scale(ZOOM_STEP));
  #size = el("button", { class: "viewer-size", onclick: () => this.#see(isWhole(this.#zoom) ? zoomed(WHOLE, 1 / this.#whole, MIDDLE) : WHOLE) });
  #hands: Hands;
  #from: HTMLElement | null = null;
  #changed: () => void;

  constructor(send: Send, changed: () => void) {
    this.#changed = changed;
    this.el.tabIndex = -1;
    const block = () => this.#pictures[this.#at]!.ref;
    const bar = el(
      "div",
      { class: "viewer-bar" },
      this.#name,
      el("div", { class: "viewer-zoom" }, this.#smaller, this.#size, this.#larger),
      el("div", { class: "viewer-acts" }, copyButton(() => send({ call: "copyBlock", block: block() })), iconButton("save", "Save", () => send({ call: "saveBlock", block: block() }))),
      iconButton("remove", "Close", () => this.close()),
    );
    this.el.append(bar, this.#stage, this.#strip.el);
    this.#hands = new Hands(this.#stage, {
      isWhole: () => isWhole(this.#zoom),
      press: (on, at) => {
        if (on instanceof HTMLImageElement) this.#closer(at);
        else if (!on.closest("p")) this.close();
      },
      pressTwice: (on, at) => on instanceof HTMLImageElement && this.#closer(at),
      move: (by) => this.#see({ ...this.#zoom, x: this.#zoom.x + by.x, y: this.#zoom.y + by.y }, false),
      pinchBegins: () => (this.#pinched = this.#zoom),
      pinch: (by, around, moved) => this.#pinch(by, around, moved),
      swipe: (across) => this.#slide(false, this.#pictures[this.#at - Math.sign(across)] ? across : across * PULLS_BACK),
      pull: (down) => this.#pull(down),
      letGo: ({ go, closes }) => {
        if (closes) return this.close();
        this.#pull(0);
        if (go && this.#pictures[this.#at + go]) this.#go(this.#at + go);
        else this.#slide(true);
      },
    });
    this.#stage.addEventListener("wheel", (event) => this.#wheel(event), { passive: false });
    this.#pinchOnAMac();
    new ResizeObserver(() => this.open && this.#see(this.#zoom, false)).observe(this.#stage);
    this.el.addEventListener("close", () => {
      this.#cells.clear();
      this.#track.replaceChildren();
      this.#strip.fill([]);
      this.#hands.forget();
      this.#pull(0);
      if (this.#from?.isConnected) this.#from.focus({ preventScroll: true });
      this.#changed();
    });
  }

  get open(): boolean {
    return this.el.open;
  }

  look(pictures: Picture[], at: number, from: HTMLElement) {
    this.#pictures = [...pictures];
    this.#from = from;
    if (!this.el.isConnected) document.body.append(this.el);
    if (!this.open) this.el.showModal();
    this.#cells.clear();
    this.#track.replaceChildren();
    this.#strip.fill(this.#pictures);
    this.#before.hidden = this.#after.hidden = this.#pictures.length === 1;
    this.#at = at;
    this.#show(false);
    this.el.focus();
    this.#changed();
  }

  close() {
    this.el.close();
    this.#changed();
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
      cell.remove();
      this.#cells.delete(i);
    }
    for (const i of [at, at + 1, at - 1]) if (this.#pictures[i] && !this.#cells.has(i)) this.#draw(i);
    for (const [i, cell] of this.#cells) cell.inert = i !== at;
    this.#slide(slides);
    this.#see(WHOLE, false);
    this.#strip.choose(at);
    this.#name.textContent = nameOf(picture) || "Image";
    this.#name.title = typeof picture.by !== "string" && picture.by.action === "read" ? picture.by.subject : this.#name.textContent;
    this.#before.disabled = at === 0;
    this.#after.disabled = at === this.#pictures.length - 1;
    if (!this.el.contains(document.activeElement) || document.activeElement?.matches(":disabled")) this.el.focus();
  }

  #draw(i: number) {
    const cell = el("div", { class: "viewer-cell" });
    cell.style.left = `${i * 100}%`;
    this.#cells.set(i, cell);
    this.#track.append(cell);
    this.#bring(this.#pictures[i]!, cell);
  }

  #bring(picture: Picture, cell: HTMLElement) {
    const image = el("img");
    image.alt = nameOf(picture);
    image.draggable = false;
    image.onload = () => cell === this.#cells.get(this.#at) && this.#see(this.#zoom, false);
    image.onerror = () => void look(src(picture), (found) => {
      if (!cell.isConnected) return;
      const why = found === "cleared" ? drawCleared(words.pictures([picture], nameOf(picture)), "noPicture") : el("p", { class: "still" }, ...drawNotNow(() => this.#bring(picture, cell)));
      cell.replaceChildren(why);
      this.#see(WHOLE, false);
    });
    image.src = src(picture);
    cell.replaceChildren(image);
  }

  get #image(): HTMLImageElement | null {
    const image = this.#cells.get(this.#at)?.querySelector("img");
    return image?.naturalWidth ? image : null;
  }

  get #whole(): number {
    const image = this.#image;
    return image ? image.offsetWidth / image.naturalWidth : 1;
  }

  #slide(eases: boolean, across = 0) {
    this.#track.classList.toggle("eases", eases);
    this.#track.style.translate = `calc(${-100 * this.#at}% + ${across}px) var(--pulled, 0px)`;
  }

  #pull(down: number) {
    this.#track.classList.toggle("eases", !down);
    this.el.style.setProperty("--pulled", `${down}px`);
    this.el.style.setProperty("--there", String(Math.max(0, 1 - down / GONE_WHEN_PULLED_PX)));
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
    const image = this.#image;
    this.#zoom = image ? within(zoom, { width: image.offsetWidth, height: image.offsetHeight }, { width: this.#stage.clientWidth, height: this.#stage.clientHeight }) : WHOLE;
    const { by, x, y } = this.#zoom;
    const isAll = isWhole(this.#zoom);
    const whole = this.#whole;
    if (image) {
      image.classList.toggle("eases", eases);
      image.style.setProperty("--by", String(by));
      image.style.transform = isAll ? "" : `translate(${x}px, ${y}px) scale(${by})`;
    }
    this.#stage.classList.toggle("zoomed", !isAll);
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
    this.#stage.addEventListener("gesturestart", (event) => {
      event.preventDefault();
      before = 1;
      if (!this.#hands.areDown) this.#pinched = this.#zoom;
    });
    this.#stage.addEventListener("gesturechange", (event) => {
      event.preventDefault();
      if (this.#hands.areDown) return;
      const pinch = event as MouseEvent & { scale: number };
      this.#pinch(pinch.scale / before, this.#hands.place(pinch), MIDDLE);
      before = pinch.scale;
    });
  }
}

function again(kind: IconName, label: string, act: () => void): HTMLButtonElement {
  return el("button", { class: "icon-button", title: label, label, onclick: act }, icon(kind));
}
