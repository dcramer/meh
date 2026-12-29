import { el, make } from "./dom.ts";

const RADIUS = 10;
const AROUND = 2 * Math.PI * RADIUS;

const circle = (kind: string) => make("circle", { class: kind, cx: "12", cy: "12", r: String(RADIUS) });

export class Ring {
  readonly el = el("span", { class: "how-far", label: "Loading" });
  #part = circle("part");
  #words = el("span");

  constructor() {
    const drawing = make("svg", { viewBox: "0 0 24 24" });
    drawing.append(circle("all"), this.#part);
    this.el.setAttribute("role", "progressbar");
    this.el.append(drawing, this.#words);
  }

  shows(part: number, words: string) {
    this.#part.setAttribute("stroke-dasharray", `${part * AROUND} ${AROUND}`);
    this.#words.textContent = words;
    this.el.setAttribute("aria-valuenow", String(Math.round(part * 100)));
    this.el.setAttribute("aria-valuetext", words);
  }
}
