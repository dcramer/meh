import type { Panel } from "./cards.ts";
import { el, iconButton } from "./dom.ts";
import { nameOf } from "./gallery.ts";
import type { Picture, Placed } from "./items.ts";
import type { Send } from "./markdown-view.ts";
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
    this.#stage = new Stage(this.el, send, { shows: (picture) => this.#shows(picture), closes: () => this.close() });
    this.#changed = changed;
    this.el.tabIndex = -1;
    this.#toPanel = iconButton("panel", "Move to the side panel", () => {
      const { block, ref } = this.#stage.picture;
      this.close();
      panel.openWhole(block, ref);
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

export function drawWholePicture(placed: Placed, send: Send): HTMLElement {
  const all = el("div", { class: "whole-picture" });
  const picture = { ...placed, key: "", by: "" };
  const stage = new Stage(all, send, {});
  all.setAttribute("role", "group");
  all.setAttribute("aria-label", nameOf(picture) || "Image");
  all.append(el("div", { class: "viewer-bar" }, stage.zoom, el("div", { class: "viewer-acts" }, ...copyAndSave(send, stage))), stage.el, stage.line);
  stage.show([picture], 0);
  return all;
}
