import { el, icon, setIcon } from "../dom.ts";
import { Drawer } from "./drawer.ts";

export interface Summary {
  mark: "wait" | "paused" | "failed";
  all: number;
  words: string;
  preview: string;
}

export class Sheet {
  readonly line: HTMLButtonElement;
  readonly drawer: Drawer;
  #mark = el("span", { class: "mark" });
  #words = el("span", { class: "tray-summary" });
  #preview = el("span", { class: "tray-preview" });
  #title = el("h2");
  #now: HTMLButtonElement;

  constructor(list: HTMLElement, sendNow: () => void, closes: () => void, changed: () => void) {
    this.line = el("button", { class: "tray-line", onclick: () => this.drawer.open() }, this.#mark, this.#words, this.#preview, icon("opens"));
    this.#now = el("button", { class: "tray-now", hidden: true, onclick: sendNow });
    this.drawer = new Drawer("Queue", this.line, el("header", {}, this.#title, this.#now), list, closes, changed);
  }

  show(summary: Summary | null) {
    this.line.hidden = !summary;
    if (!summary) return this.drawer.close();
    const { mark, all, words, preview } = summary;
    setIcon(this.#mark, mark);
    this.#title.textContent = `${all} queued`;
    this.#words.textContent = words;
    this.#preview.textContent = preview;
  }

  offerToSend(label: string | false, isReady: boolean) {
    this.#now.hidden = !label;
    this.#now.disabled = !isReady;
    if (label) this.#now.textContent = label;
  }
}
