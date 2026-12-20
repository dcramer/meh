import { el, iconButton } from "./dom.ts";
import { nameOf, src } from "./gallery.ts";
import type { Picture } from "./items.ts";
import { type Send, copyButton } from "./markdown-view.ts";
import { drawCleared, drawNotNow, look } from "./missing.ts";
import * as words from "./words.ts";

const ZOOM_STEP = 1.5;
const MOST_ZOOM = 8;

export class Viewer {
  readonly el = el("dialog", { class: "viewer", label: "Image" });
  #pictures: Picture[] = [];
  #at = 0;
  #zoom: number | null = null;
  #stage = el("div", { class: "viewer-stage" });
  #image = el("img");
  #name = el("p", { class: "viewer-name" });
  #count = el("span", { class: "viewer-count" });
  #before = iconButton("left", "Previous image", () => this.#go(-1));
  #after = iconButton("right", "Next image", () => this.#go(1));
  #turn = el("div", { class: "viewer-turn" }, this.#before, this.#count, this.#after);
  #smaller = iconButton("smaller", "Zoom out", () => this.#scale(1 / ZOOM_STEP));
  #larger = iconButton("larger", "Zoom in", () => this.#scale(ZOOM_STEP));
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
      this.#turn,
      el("div", { class: "viewer-zoom" }, this.#smaller, this.#larger),
      copyButton(() => send({ call: "copyBlock", block: block() })),
      iconButton("save", "Save", () => send({ call: "saveBlock", block: block() })),
      iconButton("remove", "Close", () => this.close()),
    );
    this.#stage.append(this.#image);
    this.#stage.addEventListener("click", (event) => event.target === this.#stage && this.close());
    this.#image.addEventListener("click", () => this.#to(this.#zoom === null ? this.#closer() : null));
    this.#image.onerror = () => this.#failed();
    this.el.append(bar, this.#stage);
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
    this.el.focus();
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

  #failed() {
    const picture = this.#pictures[this.#at]!;
    void look(src(picture), (found) => {
      if (!this.open || picture !== this.#pictures[this.#at]) return;
      const why = found === "cleared" ? drawCleared(words.pictures([picture], nameOf(picture)), "noPicture") : el("p", { class: "still" }, ...drawNotNow(() => this.#go(0)));
      this.#stage.replaceChildren(why);
    });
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
    this.#name.textContent = nameOf(picture) || "Image";
    this.#name.title = typeof picture.by !== "string" && picture.by.action === "read" ? picture.by.subject : this.#name.textContent;
    this.#count.textContent = `${at + 1} of ${this.#pictures.length}`;
    this.#turn.hidden = this.#pictures.length === 1;
    this.#before.disabled = at === 0;
    this.#after.disabled = at === this.#pictures.length - 1;
    if (!this.el.contains(document.activeElement) || document.activeElement?.matches(":disabled")) this.el.focus();
  }

  #whole(): number {
    const { naturalWidth, naturalHeight } = this.#image;
    const { clientWidth, clientHeight } = this.#stage;
    const { paddingLeft, paddingRight, paddingTop, paddingBottom } = getComputedStyle(this.#stage);
    const across = clientWidth - parseFloat(paddingLeft) - parseFloat(paddingRight);
    const down = clientHeight - parseFloat(paddingTop) - parseFloat(paddingBottom);
    return Math.min(1, across / naturalWidth, down / naturalHeight);
  }

  #closer(): number {
    const whole = this.#whole();
    return whole * ZOOM_STEP < 1 ? 1 : whole * ZOOM_STEP;
  }

  #scale(by: number) {
    if (!this.#image.naturalWidth) return;
    const whole = this.#whole();
    const zoom = Math.min(MOST_ZOOM, (this.#zoom ?? whole) * by);
    this.#to(zoom > whole * 1.01 ? zoom : null);
  }

  #to(zoom: number | null) {
    const stage = this.#stage;
    const middle = [(stage.scrollLeft + stage.clientWidth / 2) / stage.scrollWidth, (stage.scrollTop + stage.clientHeight / 2) / stage.scrollHeight] as const;
    this.#zoom = zoom;
    this.#smaller.disabled = zoom === null;
    this.#larger.disabled = zoom === MOST_ZOOM;
    stage.classList.toggle("zoomed", zoom !== null);
    this.#image.style.width = zoom === null ? "" : `${this.#image.naturalWidth * zoom}px`;
    if (zoom === null) return;
    stage.scrollLeft = middle[0] * stage.scrollWidth - stage.clientWidth / 2;
    stage.scrollTop = middle[1] * stage.scrollHeight - stage.clientHeight / 2;
  }
}
