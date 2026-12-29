import { el } from "../dom.ts";
import { nameOf } from "../gallery.ts";
import type { Picture } from "../items.ts";
import { PictureView } from "../image-loader.ts";

export class Strip {
  readonly el = el("div", { class: "viewer-strip" });
  #go: (to: number) => void;

  constructor(go: (to: number) => void) {
    this.#go = go;
  }

  fill(pictures: Picture[]) {
    this.el.hidden = pictures.length < 2;
    this.el.replaceChildren(...(this.el.hidden ? [] : pictures.map((picture, i) => this.#small(picture, i))));
  }

  choose(at: number) {
    [...this.el.children].forEach((one, i) => one.setAttribute("aria-current", String(i === at)));
    const chosen = this.el.children[at] as HTMLElement | undefined;
    if (chosen) this.el.scrollLeft = chosen.offsetLeft + chosen.offsetWidth / 2 - this.el.clientWidth / 2;
  }

  #small(picture: Picture, i: number): HTMLElement {
    const name = nameOf(picture) || `Image ${i + 1}`;
    const button = el("button", { title: name, label: name, onclick: () => this.#go(i) }, new PictureView(picture.block, { path: picture.path, waits: true }).el);
    button.tabIndex = -1;
    return button;
  }
}
