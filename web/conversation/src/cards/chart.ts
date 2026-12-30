import { el, make } from "../dom.ts";
import type { Component, Files } from "./component.ts";
import { drawJson, drawValue } from "./data.ts";
import { fromWords } from "./text-loader.ts";

export interface Chart {
  type: "bar" | "line";
  labels: string[];
  series: { name: string; values: (number | null)[] }[];
}

const MOST_SERIES = 8;
const HEIGHT = 220;
const TOP = 14;
const BOTTOM = 26;
const THICKEST = 24;
const GAP = 2;
const CHAR = 6.4;

export function readChart(value: unknown): Chart | null {
  if (typeof value !== "object" || value === null) return null;
  const { type, labels, series } = value as Record<string, unknown>;
  if ((type !== "bar" && type !== "line") || !Array.isArray(labels) || !Array.isArray(series)) return null;
  if (labels.length === 0 || series.length === 0 || series.length > MOST_SERIES) return null;
  const read = series.map((one: unknown) => {
    const { name, values } = (one ?? {}) as Record<string, unknown>;
    if (!Array.isArray(values) || values.length !== labels.length) return null;
    const numbers = values.map((v: unknown) => (typeof v === "number" && Number.isFinite(v) ? v : null));
    return { name: String(name ?? ""), values: numbers };
  });
  if (read.some((one) => one === null)) return null;
  return { type, labels: labels.map(String), series: read as Chart["series"] };
}

export function ticks(low: number, high: number, about = 4): number[] {
  if (low === high) high = low + (Math.abs(low) || 1);
  const rough = (high - low) / about;
  const power = 10 ** Math.floor(Math.log10(rough));
  const step = [1, 2, 2.5, 5, 10].map((n) => n * power).find((n) => n >= rough) ?? 10 * power;
  const first = Math.floor(low / step);
  const last = Math.ceil(high / step);
  return Array.from({ length: last - first + 1 }, (_, i) => Number(((first + i) * step).toPrecision(12)));
}

const full = new Intl.NumberFormat("en", { maximumFractionDigits: 3 });
const compact = new Intl.NumberFormat("en", { notation: "compact", maximumFractionDigits: 1 });
const words = (value: number | null) => (value === null ? "no value" : full.format(value));
const color = (index: number) => `var(--series-${index + 1})`;

export function drawChart(chart: Chart): HTMLElement {
  const plot = el("div", { class: "plot" });
  const numbers = el("div", { class: "wide", hidden: true }, table(chart));
  const toggle = el("button", {
    class: "link",
    onclick: () => {
      numbers.hidden = !numbers.hidden;
      plot.hidden = !numbers.hidden;
      toggle.textContent = numbers.hidden ? "Show numbers" : "Show chart";
    },
  }, "Show numbers");
  const legend = chart.series.length > 1 && el(
    "span",
    { class: "keys" },
    ...chart.series.map((one, i) => el("span", {}, key(chart.type, i), one.name)),
  );
  let width = 0;
  new ResizeObserver(([entry]) => {
    const now = Math.round(entry!.contentRect.width);
    if (now === 0 || now === width) return;
    width = now;
    plot.replaceChildren(...drawPlot(chart, width));
  }).observe(plot);
  return el("div", { class: "preview chart" }, plot, numbers, el("div", { class: "under" }, legend, toggle));
}

function key(type: Chart["type"], index: number): HTMLElement {
  const mark = el("i", { class: `key ${type}` });
  mark.style.background = color(index);
  return mark;
}

function table({ labels, series }: Chart): HTMLElement {
  const head = el("tr", {}, el("th"), ...series.map((one) => el("th", { class: "number" }, one.name)));
  const rows = labels.map((label, i) =>
    el("tr", {}, el("td", {}, label), ...series.map((one) => el("td", { class: "number" }, one.values[i] === null ? "" : full.format(one.values[i]!)))),
  );
  return el("table", {}, el("thead", {}, head), el("tbody", {}, ...rows));
}

let nextId = 0;

function hatch(svg: SVGSVGElement, index: number): string {
  const id = `hatch-${nextId++}`;
  const pattern = make("pattern", { id, patternUnits: "userSpaceOnUse", width: "6", height: "12" });
  for (const [x, ink] of [[0, 0.6], [2, 1], [4, 1]] as const) {
    const lines = make("path", { d: `M${x - 7} -2l8 16M${x - 1} -2l8 16`, "stroke-width": "0.7", "stroke-opacity": String(ink) });
    lines.style.stroke = color(index);
    pattern.append(lines);
  }
  svg.append(pattern);
  return `url(#${id})`;
}

function rowHatch(svg: SVGSVGElement, index: number): string {
  const id = `hatch-${nextId++}`;
  const pattern = make("pattern", { id, patternUnits: "userSpaceOnUse", width: "4", height: "14" });
  const long = [-6, -2, 2].map((x) => `M${x} 0l7 14`);
  const short = [-4, 0, 4].map((x) => `M${x} 0l4.5 9`);
  const lines = make("path", { d: [...long, ...short].join(""), "stroke-width": "0.7", "stroke-opacity": "0.75" });
  lines.style.stroke = color(index);
  pattern.append(lines);
  svg.append(pattern);
  return `url(#${id})`;
}

function fadeFrom(svg: SVGSVGElement, end: "top" | "bottom"): string {
  const id = `fade-${nextId++}`;
  const fade = make("linearGradient", { id, x2: "0", y1: end === "top" ? "0" : "1", y2: end === "top" ? "1" : "0" });
  fade.append(make("stop", { offset: "0", "stop-color": "white" }), make("stop", { offset: "1", "stop-color": "white", "stop-opacity": "0.38" }));
  const mask = make("mask", { id: `${id}-mask`, maskContentUnits: "objectBoundingBox" });
  mask.append(make("rect", { width: "1", height: "1", fill: `url(#${id})` }));
  svg.append(fade, mask);
  return `url(#${id}-mask)`;
}

const PITCH = 2;
const TONES = 6;

function chance(i: number, j: number): number {
  const n = Math.sin(i * 12.9898 + j * 78.233) * 43_758.547;
  return n - Math.floor(n);
}

export function shadeBelow(points: ([number, number] | null)[], bottom: number): string[] {
  const tones = Array<string>(TONES).fill("");
  const segments = points.flatMap((b, i) => {
    const a = points[i - 1];
    return a && b && b[0] > a[0] ? [{ a, b }] : [];
  });
  if (segments.length === 0) return tones;
  const top = Math.min(bottom, ...segments.flatMap(({ a, b }) => [a[1], b[1]]));
  const first = Math.ceil((segments[0]!.a[0] - bottom / 2) / PITCH);
  const last = Math.floor((segments.at(-1)!.b[0] - top / 2) / PITCH);
  const rows = Math.ceil((bottom - top) / PITCH);
  for (let index = first; index <= last; index++) {
    const roll = chance(index, 1);
    let shaded: boolean | null = null;
    let drawn = -1;
    let previous: string | null = null;
    let at = 0;
    for (let row = 0; row <= rows; row++) {
      const y = Math.min(top + row * PITCH, bottom);
      const x = index * PITCH + y / 2;
      while (at < segments.length && segments[at]!.b[0] < x) at++;
      const segment = segments[at];
      const inside = segment && segment.a[0] <= x;
      const ridge = inside ? segment.a[1] + ((segment.b[1] - segment.a[1]) * (x - segment.a[0])) / (segment.b[0] - segment.a[0]) : Infinity;
      if (!inside || ridge > y) {
        shaded = null;
        previous = null;
        continue;
      }
      const slope = (segment.b[1] - segment.a[1]) / (segment.b[0] - segment.a[0]);
      const isSteeperThanHatch = slope >= 2;
      shaded = isSteeperThanHatch || (shaded ?? slope > 0);
      const depth = (y - ridge) / Math.max(bottom - ridge, 0.001);
      const reach = shaded ? 0.62 + 0.3 * roll : 0.16 + 0.16 * roll;
      if (depth > reach || (!shaded && index % 3 !== 0)) {
        previous = null;
        continue;
      }
      const point = `${x.toFixed(2)} ${y.toFixed(2)}`;
      if (previous === null) drawn = -1;
      else {
        const tone = Math.ceil((shaded ? 0.85 : 0.6) * (1 - 0.7 * depth) * TONES) - 1;
        tones[tone] += drawn === tone ? `L${point}` : `M${previous}L${point}`;
        drawn = tone;
      }
      previous = point;
    }
  }
  return tones;
}

function shade(svg: SVGSVGElement, values: (number | null)[], x: (i: number) => number, y: (v: number) => number) {
  const points = values.map((value, i): [number, number] | null => (value === null ? null : [x(i), y(value)]));
  shadeBelow(points, HEIGHT - BOTTOM).forEach((d, tone) => {
    if (!d) return;
    const lines = make("path", { class: "shade", d, "stroke-opacity": String((tone + 1) / TONES) });
    lines.style.stroke = color(0);
    svg.append(lines);
  });
}

function drawPlot(chart: Chart, width: number): Node[] {
  const { labels, series, type } = chart;
  const values = series.flatMap((one) => one.values).filter((v) => v !== null);
  const longest = Math.max(...labels.map((label) => label.length)) * CHAR;
  const bars = type === "bar";
  if (bars && longest > (width - 40) / labels.length - 8 && values.every((v) => v >= 0)) {
    return [drawRows(chart, Math.max(...values, 0))];
  }

  const low = Math.min(...values, bars ? 0 : Infinity);
  const high = Math.max(...values, bars ? 0 : -Infinity);
  const marks = ticks(Number.isFinite(low) ? low : 0, Number.isFinite(high) ? high : 1);
  const [bottom, top] = [marks[0]!, marks.at(-1)!];
  const short = Math.max(...marks.map(Math.abs)) >= 10_000 ? compact : full;
  const left = Math.max(...marks.map((mark) => short.format(mark).length)) * CHAR + 10;
  const right = 10;
  const y = (value: number) => TOP + (1 - (value - bottom) / (top - bottom)) * (HEIGHT - TOP - BOTTOM);
  const slot = (width - left - right) / labels.length;
  const x = (i: number) => left + slot * (i + 0.5);

  const svg = make("svg", { width: String(width), height: String(HEIGHT), role: "img", tabindex: "0" });
  svg.setAttribute("aria-label", describe(chart));
  const text = (at: string, content: string, where: Record<string, string>) => {
    const node = make("text", { class: at, ...where });
    node.textContent = content;
    svg.append(node);
  };
  for (const mark of marks) {
    const line = { x1: String(left), x2: String(width - right), y1: String(y(mark)), y2: String(y(mark)) };
    svg.append(make("line", { class: mark === 0 && bars ? "base" : "grid", ...line }));
    text("tick", short.format(mark), { x: String(left - 8), y: String(y(mark) + 4), "text-anchor": "end" });
  }
  const every = Math.max(1, Math.ceil((longest + 12) / slot));
  labels.forEach((label, i) => {
    if (i % every) return;
    const anchor = i === 0 && longest > slot ? "start" : "middle";
    const at = anchor === "start" ? left : Math.min(x(i), width - (label.length * CHAR) / 2);
    text("tick", label, { x: String(at), y: String(HEIGHT - 6), "text-anchor": anchor });
  });

  const hair = make("line", { class: "hair", y1: String(TOP), y2: String(HEIGHT - BOTTOM) });
  if (bars) {
    const thick = Math.min(THICKEST, (slot * 0.8 - GAP * (series.length - 1)) / series.length);
    const group = thick * series.length + GAP * (series.length - 1);
    const [up, down] = [fadeFrom(svg, "top"), fadeFrom(svg, "bottom")];
    series.forEach((one, s) => {
      const fill = hatch(svg, s);
      one.values.forEach((value, i) => {
        if (value === null) return;
        const from = x(i) - group / 2 + s * (thick + GAP);
        const end = y(value);
        const d = barPath(from, y(0), thick, end);
        const bar = make("g", { "data-at": String(i) });
        const cap = make("path", { d });
        cap.style.fill = color(s);
        const inner = "calc(100% - 1px)";
        cap.style.clipPath = value < 0
          ? `polygon(0 ${inner}, ${inner} ${inner}, ${inner} 0, 100% 0, 100% 100%, 0 100%) fill-box`
          : `polygon(0 0, 100% 0, 100% 100%, ${inner} 100%, ${inner} 1px, 0 1px) fill-box`;
        bar.append(make("path", { d, fill, mask: value < 0 ? down : up }), cap);
        svg.append(bar);
      });
    });
  } else {
    shade(svg, series[0]!.values, x, y);
    svg.append(hair);
    series.forEach((one, s) => {
      const line = make("path", { class: "line-mark", d: linePath(one.values, x, y) });
      line.style.stroke = color(s);
      svg.append(line);
      const last = one.values.findLastIndex((value) => value !== null);
      if (last >= 0) svg.append(dot(x(last), y(one.values[last]!), s));
    });
  }

  const tip = el("div", { class: "tip", hidden: true });
  let at = -1;
  const look = (next: number) => {
    if (next === at) return;
    at = next;
    tip.hidden = at < 0;
    svg.querySelectorAll(".seen").forEach((node) => node.remove());
    hair.classList.toggle("on", at >= 0);
    svg.classList.toggle("looking", at >= 0);
    svg.querySelectorAll("[data-at]").forEach((bar) => bar.classList.toggle("on", bar.getAttribute("data-at") === String(at)));
    if (at < 0) return;
    hair.setAttribute("x1", String(x(at)));
    hair.setAttribute("x2", String(x(at)));
    tip.replaceChildren(
      el("p", {}, labels[at]!),
      ...series.map((one, s) => el("p", {}, series.length > 1 && key("line", s), el("strong", {}, words(one.values[at]!)), series.length > 1 && ` ${one.name}`)),
    );
    if (!bars) {
      series.forEach((one, s) => {
        const value = one.values[at];
        if (value === null || value === undefined) return;
        const seen = dot(x(at), y(value), s);
        seen.classList.add("seen");
        svg.append(seen);
      });
    }
    const after = x(at) + 12 + tip.offsetWidth < width;
    tip.style.left = `${after ? x(at) + 12 : Math.max(0, x(at) - 12 - tip.offsetWidth)}px`;
  };
  svg.addEventListener("pointermove", (event) => {
    look(Math.max(0, Math.min(labels.length - 1, Math.floor((event.offsetX - left) / slot))));
  });
  svg.addEventListener("pointerleave", () => look(-1));
  svg.addEventListener("blur", () => look(-1));
  svg.addEventListener("keydown", (event) => {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[event.key];
    if (!step) return;
    event.preventDefault();
    look(Math.max(0, Math.min(labels.length - 1, at < 0 && step < 0 ? labels.length - 1 : at + step)));
  });
  return [svg, tip];
}

function drawRows({ labels, series }: Chart, most: number): HTMLElement {
  const rows = labels.map((label, i) =>
    el(
      "div",
      { class: "bar-row" },
      el("span", { class: "bar-name" }, label),
      el(
        "span",
        { class: "bar-group" },
        ...series.map((one, s) => {
          const bar = make("svg", { "aria-hidden": "true" });
          bar.style.width = `calc((100% - 72px) * ${most > 0 ? (one.values[i] ?? 0) / most : 0})`;
          const top = make("rect", { width: "100%", height: "1" });
          const end = make("rect", { x: "100%", width: "1", height: "100%", transform: "translate(-1)" });
          top.style.fill = end.style.fill = color(s);
          bar.append(make("rect", { width: "100%", height: "100%", fill: rowHatch(bar, s) }), top, end);
          return el("span", { class: "bar-line" }, bar, el("span", { class: "bar-value" }, one.values[i] === null ? "" : full.format(one.values[i]!)));
        }),
      ),
    ),
  );
  return el("div", { class: "bar-rows" }, ...rows);
}

function describe({ type, labels, series }: Chart): string {
  const names = series.map((one) => one.name).filter(Boolean).join(", ");
  const span = `${labels[0]} to ${labels.at(-1)}`;
  return `${type === "bar" ? "Bar" : "Line"} chart${names && ` of ${names}`}, ${span}. Use the arrow keys to read values.`;
}

function dot(x: number, y: number, index: number): SVGCircleElement {
  const node = make("circle", { class: "dot", cx: String(x), cy: String(y), r: "4" });
  node.style.fill = color(index);
  return node;
}

function barPath(x: number, base: number, width: number, end: number): string {
  return `M${x} ${base}V${end}H${x + width}V${base}Z`;
}

export function linePath(values: (number | null)[], x: (i: number) => number, y: (v: number) => number): string {
  let path = "";
  let pen = "M";
  values.forEach((value, i) => {
    if (value === null) return void (pen = "M");
    path += `${pen}${Number(x(i).toFixed(2))} ${Number(y(value).toFixed(2))}`;
    pen = "L";
  });
  return path;
}

export const chart: Component<Files> = {
  draws: (block, its) =>
    fromWords(block, its, (text) =>
      drawJson(text, its.most, (value) => {
        const read = readChart(value);
        return read ? drawChart(read) : drawValue(value, its.most);
      }),
    ),
};
