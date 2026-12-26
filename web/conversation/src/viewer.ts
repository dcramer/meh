import type { Panel } from "./cards/card.ts";
import { el, iconButton } from "./dom.ts";
import { nameOf } from "./gallery.ts";
import type { Picture, Placed } from "./items.ts";
import type { Send } from "./markdown-view.ts";
import type { GalleryItem } from "./proto.ts";
import { Stage, copyAndSave } from "./viewer/stage.ts";

export class Viewer {
  readonly el = el("dialog", { class: "viewer", label: "Image" });
  #stage: Stage;
  #name = el("p", { class: "viewer-name" });
  #toPanel: HTMLButtonElement;
  #panel: Panel;
  #from: HTMLElement | null = null;
  #changed: () => void;

  constructor(send: Send, panel: Panel, changed: () => void) {
    this.#panel = panel;
    this.#stage = new Stage(this.el, { shows: (picture) => this.#shows(picture), closes: () => this.close() });
    this.#changed = changed;
    this.el.tabIndex = -1;
    this.#toPanel = iconButton("panel", "Move to the side panel", () => {
      const items: GalleryItem[] = this.#stage.pictures.map((picture) => {
        if (picture.path) {
          const mime = picture.block.type === "resource_link" ? picture.block.mime : undefined;
          const bytes = picture.block.type === "resource_link" ? picture.block.bytes : undefined;
          return { is: "file", path: picture.path, ...(mime && { mime }), ...(bytes !== undefined && { bytes }) };
        }
        return { is: "block", seq: picture.ref.seq, index: picture.ref.index };
      });
      const at = this.#stage.at;
      this.close();
      panel.openGallery(items, at);
    });
    const bar = el(
      "div",
      { class: "viewer-bar" },
      this.#name,
      this.#stage.zoom,
      el("div", { class: "viewer-acts" }, this.#toPanel, ...copyAndSave(send, this.#stage)),
      iconButton("close", "Close", () => this.close()),
    );
    this.el.append(bar, this.#stage.el, this.#stage.line, this.#stage.strip.el);
    this.el.addEventListener("close", () => {
      if (this.open) return;
      this.#stage.clear();
      if (this.#from?.isConnected) this.#from.focus({ preventScroll: true });
      this.#changed();
    });
  }

  get open(): boolean {
    return this.el.open;
  }

  look(pictures: Picture[], at: number, from: HTMLElement) {
    this.#from = from;
    this.#toPanel.hidden = !this.#panel.hasPanel;
    if (!this.el.isConnected) document.body.append(this.el);
    if (!this.open) this.el.showModal();
    this.#stage.show(pictures, at);
    this.el.focus();
    this.#changed();
  }

  close() {
    this.el.close();
    this.#changed();
  }

  key(key: string): boolean {
    return this.#stage.key(key);
  }

  #shows(picture: Picture) {
    this.#name.textContent = nameOf(picture) || "Image";
    this.#name.title = typeof picture.by !== "string" && picture.by.action === "read" ? picture.by.subject : this.#name.textContent;
    if (!this.el.contains(document.activeElement) || document.activeElement?.matches(":disabled")) this.el.focus();
  }
}

export function drawWholeGallery(pictures: Picture[], at: number, send: Send): { el: HTMLElement; stage: Stage } {
  const all = el("div", { class: "whole-picture" });
  const name = el("p", { class: "viewer-name", hidden: pictures.length < 2 });
  const stage = new Stage(all, {
    shows: (picture) => {
      const label = nameOf(picture) || "Image";
      name.textContent = label;
      name.title = label;
      all.setAttribute("aria-label", label);
    },
  });
  all.setAttribute("role", "group");
  all.append(
    el("div", { class: "viewer-bar" }, name, stage.zoom, el("div", { class: "viewer-acts" }, ...copyAndSave(send, stage))),
    stage.el,
    stage.line,
    stage.strip.el,
  );
  stage.show(pictures, at);
  return { el: all, stage };
}

export function drawWholePicture(placed: Placed, send: Send, path?: string): HTMLElement {
  const picture: Picture = { ...placed, key: path ?? "", by: "", ...(path && { path }) };
  return drawWholeGallery([picture], 0, send).el;
}
