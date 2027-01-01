export interface Inks {
  ground: string;
  ink: string;
  quiet: string;
  line: string;
  series: readonly string[];
  theme: ReadonlySet<string>;
}

const SVG = "http://www.w3.org/2000/svg";
const OUTLINE = 1.15;
const THICK = 2.4;
const CAST = 5;
const CORNER = 8;
const SMALLEST_ROUNDED = 24;
const LEAST_CONTRAST = 1.5;
const HATCH = { pitch: 2.6, weight: 0.85, lines: 4 };

const SHAPES = "rect, polygon, path, circle, ellipse, line, polyline";
const NODES = ".node, .actor-top, .actor-bottom, .notes > *, .mindmap-node, .packetBlock";
const QUIET_WORDS = ".cluster text, .cluster-label, .edgeLabel text, .edgeTerminals text, .messageText, .loopText";
const BARS = ".task, .pieCircle, .legend rect, [class*=bar-plot] rect";
const CURVES = "[class*=radarCurve-], [class*=radarLegendBox-]";
const GRID = ".radarGraticule, .treemapLeaf, .treemapSection rect";
const ON_BARS = ".taskText, text.slice";

const make = (tag: string, attributes: Record<string, string | number>) => {
  const node = document.createElementNS(SVG, tag);
  for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, String(value));
  return node;
};

const all = (root: Element, selector: string) => [...root.querySelectorAll<SVGElement>(selector)];

function paintOf(shape: SVGElement, name: "fill" | "stroke"): string {
  const own = shape.style.getPropertyValue(name) || shape.getAttribute(name);
  if (own) return own.toLowerCase();
  const from = shape.parentElement;
  return from instanceof SVGElement ? paintOf(from, name) : "";
}

function paint(shape: SVGElement, paints: Record<string, string | number>) {
  for (const [name, value] of Object.entries(paints)) {
    shape.style.removeProperty(name);
    shape.setAttribute(name, String(value));
  }
}

function brightness(colour: string): number | null {
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/.exec(colour)?.[1];
  const numbers = hex
    ? (hex.length === 3 ? [...hex].map((digit) => digit + digit) : hex.match(/../g)!).map((pair) => parseInt(pair, 16))
    : /^rgba?\(([^)]+)\)$/.exec(colour)?.[1]?.split(/[\s,/]+/).slice(0, 3).map(Number);
  if (numbers?.length !== 3 || !numbers.every(Number.isFinite)) return null;
  const [r, g, b] = numbers.map((n) => (n / 255 <= 0.03928 ? n / 255 / 12.92 : ((n / 255 + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
}

function isSeenOn(ground: string, colour: string): boolean {
  const [a, b] = [brightness(colour), brightness(ground)];
  return a !== null && b !== null && (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05) >= LEAST_CONTRAST;
}

class Engraver {
  #root: SVGSVGElement;
  #inks: Inks;
  #hatches = new Map<string, string>();

  constructor(root: SVGSVGElement, inks: Inks) {
    this.#root = root;
    this.#inks = inks;
  }

  hatch(colour: string): string {
    const known = this.#hatches.get(colour);
    if (known) return known;
    const id = `${this.#root.id}-hatch-${this.#hatches.size}`;
    const across = HATCH.pitch * HATCH.lines;
    const pattern = make("pattern", { id, patternUnits: "userSpaceOnUse", width: across, height: across });
    const d = Array.from({ length: HATCH.lines * 2 + 1 }, (_, i) => `M${i * HATCH.pitch + 1} -1L${i * HATCH.pitch - across - 1} ${across + 1}`).join("");
    pattern.append(make("path", { d, stroke: colour, "stroke-width": HATCH.weight }));
    this.#root.prepend(pattern);
    this.#hatches.set(colour, `url(#${id})`);
    return `url(#${id})`;
  }

  #isOwn(colour: string): boolean {
    return colour !== "" && !this.#inks.theme.has(colour) && isSeenOn(this.#inks.ground, colour);
  }

  #line(shape: SVGElement) {
    if (paintOf(shape, "stroke") !== "none" && !this.#isOwn(paintOf(shape, "stroke"))) paint(shape, { stroke: this.#inks.ink });
  }

  node(node: SVGElement) {
    const { ground, ink, quiet, line } = this.#inks;
    const shapes = node.matches(SHAPES) ? [node] : all(node, SHAPES);
    const face = shapes.find((shape) => !["none", "transparent", ""].includes(paintOf(shape, "fill")) && shape.localName !== "line");
    const isMark = node.matches(".actor-man") || !!face?.matches(".state-start, .state-end") || (!!face && paintOf(face, "fill") === line);
    const own = face && [paintOf(face, "fill"), paintOf(face, "stroke")].find((colour) => this.#isOwn(colour));
    for (const shape of shapes) {
      if (shape.matches("[class*=node-line]")) {
        shape.remove();
        continue;
      }
      const isSolid = paintOf(shape, "fill") === line || shape.matches(".end-state-inner");
      const isInside = shape !== face && !isMark;
      const isBare = paintOf(shape, "fill") === "none" || isInside;
      paint(shape, {
        fill: isSolid ? ink : isBare ? "none" : ground,
        "stroke-width": OUTLINE,
        "stroke-linejoin": "round",
      });
      if (paintOf(shape, "stroke") !== "none") paint(shape, { stroke: own ?? (shape.matches(".divider") ? quiet : ink) });
    }
    if (face && !isMark) {
      paint(face, { stroke: own ?? ink });
      if (!node.querySelector("[class*=row-rect]")) this.#round(face);
      this.#cast(face, own ?? quiet);
    }
    for (const words of all(node, "text, tspan")) if (paintOf(words, "fill") !== ink) paint(words, { fill: ink });
  }

  #round(face: SVGElement) {
    const height = Number(face.getAttribute("height"));
    if (face.localName !== "rect" || height < SMALLEST_ROUNDED) return;
    face.setAttribute("rx", String(Math.max(Number(face.getAttribute("rx")), Math.min(CORNER, height / 4))));
    face.removeAttribute("ry");
  }

  #cast(face: SVGElement, colour: string) {
    const shadow = face.cloneNode(false) as SVGElement;
    for (const name of ["id", "class", "style", "data-id", "data-ast"]) shadow.removeAttribute(name);
    paint(shadow, { fill: this.hatch(colour), stroke: "none" });
    const moved = make("g", { transform: `translate(${CAST} ${CAST})` });
    moved.append(shadow);
    face.before(moved);
  }

  edge(edge: SVGElement) {
    if (edge.matches(".edge-thickness-invisible")) return;
    const { ground, ink, line } = this.#inks;
    const width = edge.matches(".edge-thickness-thick") ? THICK : OUTLINE;
    for (const shape of edge.matches(SHAPES) ? [edge] : all(edge, SHAPES)) {
      this.#line(shape);
      if (!shape.closest(".marker, .arrowhead")) {
        paint(shape, { "stroke-width": width });
        continue;
      }
      const fill = paintOf(shape, "fill");
      if (fill === "none" || this.#isOwn(fill) && !/^(?:#fff|#ffffff|white)$/.test(fill)) continue;
      paint(shape, { fill: fill === line || this.#inks.theme.has(fill) && fill !== ground ? ink : ground });
    }
  }

  run() {
    const { ground, ink, quiet, series } = this.#inks;
    for (const node of all(this.#root, NODES)) this.node(node);
    for (const edge of all(this.#root, ".edge, .transition, .message, .mindmap-edges path")) this.edge(edge);
    for (const inner of all(this.#root, ".statediagram-cluster > .inner")) inner.remove();
    for (const shape of all(this.#root, ":is(.cluster, .statediagram-cluster) :is(rect, path, polygon)")) {
      const stroke = this.#isOwn(paintOf(shape, "stroke")) ? paintOf(shape, "stroke") : quiet;
      paint(shape, { fill: "none", stroke, "stroke-width": 0.9, "stroke-dasharray": "2 3", "stroke-linecap": "round" });
      if (shape.localName === "rect") shape.setAttribute("rx", String(CORNER + 4));
    }
    for (const shape of all(this.#root, ".edgeLabel :is(rect, path)")) paint(shape, { stroke: "none" });
    for (const shape of all(this.#root, "[class*=activation], .labelBox")) paint(shape, { fill: ground, stroke: quiet, "stroke-width": 0.9 });
    for (const shape of all(this.#root, ".loopLine")) paint(shape, { stroke: quiet, "stroke-width": 0.9 });
    for (const words of all(this.#root, QUIET_WORDS)) paint(words, { fill: quiet });
    for (const ring of all(this.#root, ".pieOuterCircle")) ring.remove();
    for (const shape of all(this.#root, GRID)) paint(shape, { fill: "none", stroke: quiet, "stroke-width": 0.9, "stroke-opacity": 0.6 });
    for (const link of all(this.#root, ".link")) link.style.removeProperty("mix-blend-mode");
    for (const labels of all(this.#root, ".node-labels")) this.#root.append(labels);
    for (const curve of all(this.#root, CURVES)) {
      const colour = series[Number(/-(\d+)/.exec(curve.getAttribute("class")!)![1]) % series.length]!;
      paint(curve, { fill: this.hatch(colour), stroke: colour, "stroke-width": 1.5 });
    }
    for (const bar of all(this.#root, BARS)) {
      const colour = paintOf(bar, "fill");
      if (colour && colour !== "none") paint(bar, { fill: this.hatch(colour), stroke: colour, "stroke-width": 1, opacity: 1 });
    }
    for (const words of all(this.#root, ON_BARS)) {
      paint(words, { fill: ink, stroke: ground, "stroke-width": 4, "paint-order": "stroke", "stroke-linejoin": "round" });
    }
  }
}

export const engrave = (root: SVGSVGElement, inks: Inks) => new Engraver(root, inks).run();
