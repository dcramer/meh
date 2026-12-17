import { NOT_LOADED } from "./cards.ts";
import { el, icon, patch } from "./dom.ts";
import { nameOf, src } from "./gallery.ts";
import { drawParts } from "./item-view.ts";
import type { Picture } from "./items.ts";
import { type Send, copied } from "./markdown-view.ts";
import * as words from "./words.ts";

const ZOOM_STEP = 1.5;
const MOST_ZOOM = 8;

export class Viewer {
  readonly el = el("dialog", { class: "viewer", label: "Image" });
  #send: Send;
  #pictures: Picture[] = [];
  #at = 0;
  #zoom: number | null = null;
  #stage = el("div", { class: "viewer-stage" });
  #image = el("img");
  #about = el("p", { class: "viewer-about" });
  #before = el("button", { class: "button", label: "Previous image", onclick: () => this.#go(-1) }, icon("left"));
  #after = el("button", { class: "button", label: "Next image", onclick: () => this.#go(1) }, icon("right"));
  #from: HTMLElement | null = null;
  #changed: () => void;

  constructor(send: Send, changed: () => void) {
    this.#send = send;
    this.#changed = changed;
    const block = () => this.#pictures[this.#at]!.ref;
    const copy = el("button", { class: "button", onclick: () => copied(copy, send, { call: "copyBlock", block: block() }) }, "Copy");
    const bar = el(
      "div",
      { class: "viewer-bar" },
      this.#about,
      this.#before,
      this.#after,
      el("button", { class: "button", label: "Zoom out", onclick: () => this.#scale(1 / ZOOM_STEP) }, "−"),
      el("button", { class: "button", label: "Zoom in", onclick: () => this.#scale(ZOOM_STEP) }, "+"),
      copy,
      el("button", { class: "button", onclick: () => this.#send({ call: "saveBlock", block: block() }) }, "Save"),
      el("button", { class: "button main", onclick: () => this.close() }, "Close"),
    );
    this.#stage.append(this.#image);
    this.#stage.addEventListener("click", (event) => event.target === this.#stage && this.close());
    this.#image.addEventListener("click", () => this.#to(this.#zoom === null ? 1 : null));
    this.#image.onerror = () => this.#stage.replaceChildren(el("p", { class: "still" }, NOT_LOADED));
    this.el.append(this.#stage, bar);
    this.el.addEventListener("close", () => {
      this.#image.removeAttribute("src");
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
    this.#at = at;
    if (!this.el.isConnected) document.body.append(this.el);
    if (!this.open) this.el.showModal();
    this.#go(0);
    this.#changed();
  }

  close() {
    this.el.close();
    this.#changed();
  }

  key(key: string): boolean {
    if (key === "ArrowLeft") this.#go(-1);
    else if (key === "ArrowRight") this.#go(1);
    else if (key === "+" || key === "=") this.#scale(ZOOM_STEP);
    else if (key === "-") this.#scale(1 / ZOOM_STEP);
    else if (key === "0") this.#to(null);
    else return false;
    return true;
  }

  #go(by: number) {
    const at = this.#at + by;
    const picture = this.#pictures[at];
    if (!picture) return;
    this.#at = at;
    this.#to(null);
    this.#image.alt = nameOf(picture);
    this.#image.src = src(picture);
    this.#stage.replaceChildren(this.#image);
    const many = this.#pictures.length > 1;
    const name = nameOf(picture);
    const about: words.Part[] = [name || (many ? `Image ${at + 1}` : "Image"), many && name ? `, ${at + 1}` : "", many ? ` of ${this.#pictures.length}` : ""];
    const from = words.source(picture.by);
    patch(this.#about, drawParts([...about, ...(from ? [", from ", from] : [])], this.#send));
    this.#before.hidden = this.#after.hidden = !many;
    this.#before.disabled = at === 0;
    this.#after.disabled = at === this.#pictures.length - 1;
  }

  #scale(by: number) {
    const { naturalWidth, clientWidth } = this.#image;
    if (naturalWidth) this.#to(Math.min(MOST_ZOOM, Math.max(0.1, (this.#zoom ?? clientWidth / naturalWidth) * by)));
  }

  #to(zoom: number | null) {
    const stage = this.#stage;
    const middle = [(stage.scrollLeft + stage.clientWidth / 2) / stage.scrollWidth, (stage.scrollTop + stage.clientHeight / 2) / stage.scrollHeight] as const;
    this.#zoom = zoom;
    stage.classList.toggle("zoomed", zoom !== null);
    this.#image.style.width = zoom === null ? "" : `${this.#image.naturalWidth * zoom}px`;
    if (zoom === null) return;
    stage.scrollLeft = middle[0] * stage.scrollWidth - stage.clientWidth / 2;
    stage.scrollTop = middle[1] * stage.scrollHeight - stage.clientHeight / 2;
  }
}
