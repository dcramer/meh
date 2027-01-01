import type { Panel } from "./cards/card.ts";
import { el, iconButton, isNewTab, name } from "./dom.ts";
import { galleryItems, nameOf } from "./gallery.ts";
import type { Picture, Placed } from "./items.ts";
import type { Send } from "./markdown-view.ts";
import type { DiagramPreview } from "./mermaid/view.ts";
import { ImageAnnotator } from "./replies/image.ts";
import { Stage, copyAndSave } from "./viewer/stage.ts";

export class Viewer {
  readonly el = el("dialog", { class: "viewer", label: "Image" });
  #stage: Stage;
  #annotator: ImageAnnotator;
  #name = el("p", { class: "viewer-name" });
  #toPanel: HTMLButtonElement;
  #toTab: HTMLButtonElement | null = null;
  #copy: HTMLButtonElement;
  #save: HTMLButtonElement;
  #diagram: DiagramPreview | null = null;
  #panel: Panel;
  #from: HTMLElement | null = null;
  #changed: () => void;

  constructor(send: Send, panel: Panel, changed: () => void) {
    this.#panel = panel;
    this.#stage = new Stage(this.el, { shows: (picture) => this.#shows(picture), closes: () => this.close() });
    this.#annotator = new ImageAnnotator(this.#stage, send, () => this.close());
    this.#changed = changed;
    this.el.tabIndex = -1;
    const openIn = (inTab: boolean) => {
      const items = galleryItems(this.#stage.pictures);
      const at = this.#stage.at;
      this.close();
      panel.openGallery(items, at, inTab);
    };
    this.#toPanel = iconButton("panel", "Open in split", (event) => openIn(isNewTab(event)));
    [this.#copy, this.#save] = copyAndSave(send, this.#stage, () => this.#diagram?.source);
    const bar = el(
      "div",
      { class: "viewer-bar" },
      this.#name,
      this.#stage.zoom,
      el("div", { class: "viewer-acts" }, this.#annotator.button, this.#toPanel, this.#copy, this.#save),
      iconButton("close", "Close", () => this.close()),
    );
    this.el.append(bar, this.#stage.el, this.#stage.line, this.#stage.strip.el);
    this.el.addEventListener("close", () => {
      if (this.open) return;
      this.#diagram = null;
      this.#annotator.cancel();
      this.#stage.clear();
      if (this.#from?.isConnected) this.#from.focus({ preventScroll: true });
      this.#changed();
    });
  }

  get open(): boolean {
    return this.el.open;
  }

  get activeDiagram(): DiagramPreview | null {
    return this.open ? this.#diagram : null;
  }

  look(pictures: Picture[], at: number, from: HTMLElement) {
    this.#diagram = null;
    this.el.style.removeProperty("--picture-ground");
    this.#from = from;
    this.el.setAttribute("aria-label", "Image");
    name(this.#copy, "Copy");
    this.#annotator.button.hidden = false;
    this.#save.hidden = false;
    this.#toPanel.hidden = !this.#panel.hasPanel;
    if (this.#panel.hasPanel) {
      if (!this.#toTab) {
        this.#toTab = iconButton("tab", "Open expanded", () => {
          const items = galleryItems(this.#stage.pictures);
          const cur = this.#stage.at;
          this.close();
          this.#panel.openGallery(items, cur, true);
        });
      }
      if (!this.#toTab.isConnected) this.#toPanel.after(this.#toTab);
      this.#toTab.hidden = false;
    } else if (this.#toTab?.isConnected) {
      this.#toTab.remove();
    }
    if (!this.el.isConnected) document.body.append(this.el);
    if (!this.open) this.el.showModal();
    this.#stage.show(pictures, at);
    this.el.focus();
    this.#changed();
  }

  lookDiagram(diagram: DiagramPreview, from: HTMLElement) {
    this.#diagram = diagram;
    this.#from = from;
    this.el.style.setProperty("--picture-ground", `var(--${diagram.surface.replace("_", "-")})`);
    this.el.setAttribute("aria-label", diagram.title || "Diagram");
    name(this.#copy, "Copy source");
    this.#annotator.button.hidden = true;
    this.#save.hidden = true;
    this.#toPanel.hidden = true;
    if (this.#toTab) this.#toTab.hidden = true;
    const picture: Picture = {
      block: {
        type: "image",
        mime: "image/svg+xml",
        data: { text: diagram.svg },
        size: { width: diagram.width, height: diagram.height },
        name: diagram.title || "Diagram",
      },
      ref: { seq: 0, index: 0 },
      key: "mermaid",
      by: "",
    };
    if (!this.el.isConnected) document.body.append(this.el);
    if (!this.open) this.el.showModal();
    this.#stage.show([picture], 0);
    this.el.focus();
    this.#changed();
  }

  updateDiagram(svg: string, width: number, height: number) {
    if (!this.open || !this.#diagram) return;
    this.#diagram = { ...this.#diagram, svg, width, height };
    const picture: Picture = {
      block: {
        type: "image",
        mime: "image/svg+xml",
        data: { text: svg },
        size: { width, height },
        name: this.#diagram.title || "Diagram",
      },
      ref: { seq: 0, index: 0 },
      key: "mermaid",
      by: "",
    };
    this.#stage.replaceCurrent(picture);
  }

  close() {
    this.#annotator.cancel();
    this.el.close();
    this.#changed();
  }

  cancelAnnotate(): boolean {
    if (!this.#annotator.cancel()) return false;
    this.#changed();
    return true;
  }

  key(key: string): boolean {
    if (key === "Escape" && this.cancelAnnotate()) return true;
    return this.#stage.key(key);
  }

  #shows(picture: Picture) {
    this.#annotator.cancel();
    this.#name.textContent = nameOf(picture) || "Image";
    this.#name.title = typeof picture.by !== "string" && picture.by.action === "read" ? picture.by.subject : this.#name.textContent;
    if (!this.el.contains(document.activeElement) || document.activeElement?.matches(":disabled")) this.el.focus();
  }
}

export function drawWholeGallery(
  pictures: Picture[],
  at: number,
  send: Send,
  onAnnotateChange?: () => void,
): { el: HTMLElement; stage: Stage; annotator: ImageAnnotator } {
  const all = el("div", { class: "whole-picture" });
  const name = el("p", { class: "viewer-name", hidden: pictures.length < 2 });
  let reportedAt = -1;
  const stage = new Stage(all, {
    shows: (picture) => {
      annotator?.cancel();
      const label = nameOf(picture) || "Image";
      name.textContent = label;
      name.title = label;
      all.setAttribute("aria-label", label);
      if (pictures.length > 1 && stage.at !== reportedAt) {
        reportedAt = stage.at;
        send({ call: "galleryAt", at: stage.at });
      }
    },
  });
  const annotator = new ImageAnnotator(stage, send, undefined, onAnnotateChange);
  all.setAttribute("role", "group");
  all.append(
    el("div", { class: "viewer-bar" }, name, stage.zoom, el("div", { class: "viewer-acts" }, annotator.button, ...copyAndSave(send, stage))),
    stage.el,
    stage.line,
    stage.strip.el,
  );
  stage.show(pictures, at);
  return { el: all, stage, annotator };
}

export function drawWholePicture(placed: Placed, send: Send, path?: string): HTMLElement {
  const picture: Picture = { ...placed, key: path ?? "", by: "", ...(path && { path }) };
  return drawWholeGallery([picture], 0, send).el;
}
