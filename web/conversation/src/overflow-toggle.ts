import { el, icon } from "./dom.ts";

const MOST = 5;

export const ARE_SHOWN = MOST - 1;
export const SUBTHREADS_SHOWN = 3;

export const isMany = (rows: number) => rows > MOST;

export class Rest {
  readonly el: HTMLElement;
  #mark = el("span", { class: "mark" });
  #said = el("span");
  #button: HTMLButtonElement;

  constructor(toggle: () => void) {
    this.#button = el("button", { class: "act", onclick: toggle }, this.#said, icon("opens"));
    this.el = el("li", { class: "rest" }, this.#mark, this.#button);
  }

  focus() {
    this.#button.focus();
  }

  show(said: string, isOpen: boolean, mark: Element | null = null) {
    this.#button.setAttribute("aria-expanded", String(isOpen));
    this.#said.textContent = isOpen ? "Show fewer" : said;
    this.#mark.replaceChildren(...(mark && !isOpen ? [mark] : []));
  }
}
