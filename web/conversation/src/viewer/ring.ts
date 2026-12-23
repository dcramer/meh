import { el } from "../dom.ts";

const SVG = "http://www.w3.org/2000/svg";
const RADIUS = 10;
const AROUND = 2 * Math.PI * RADIUS;

function circle(kind: string): SVGCircleElement {
  const node = document.createElementNS(SVG, "circle");
  node.setAttribute("class", kind);
  for (const [name, value] of [["cx", 12], ["cy", 12], ["r", RADIUS]] as const) node.setAttribute(name, String(value));
  return node;
}

export class Ring {
  readonly el = el("span", { class: "how-far", label: "Loading the original" });
  #part = circle("part");
  #words = el("span");

  constructor() {
    const drawing = document.createElementNS(SVG, "svg");
    drawing.setAttribute("viewBox", "0 0 24 24");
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
