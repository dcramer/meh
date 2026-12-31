import { readFileSync, writeFileSync } from "node:fs";

const LIGHT_FROM_UPPER_LEFT = [-0.6, -0.8];
const SMALL = { lightest: 1.15, heaviest: 2.5, line: 2, end: 0.55, taper: 3, pitch: 2.7, weight: 0.3 };
const LARGE = { lightest: 0.7, heaviest: 1.55, line: 1.15, end: 0.25, taper: 4.5, pitch: 1.3, weight: 0.33 };
const SMALLEST_SHADED = 6.2;
const STEP = 0.35;

const round = (n) => String(Math.round(n * 100) / 100);
const smooth = (from, to, x) => {
  const t = Math.min(1, Math.max(0, (x - from) / (to - from)));
  return t * t * (3 - 2 * t);
};
const between = (a, b, t) => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
const distance = (a, b) => Math.hypot(b[0] - a[0], b[1] - a[1]);
function arc(from, [rx, ry, turn, large, sweep, x, y]) {
  if (!rx || !ry) return [[x, y]];
  const phi = (turn * Math.PI) / 180;
  const [cos, sin] = [Math.cos(phi), Math.sin(phi)];
  const [dx, dy] = [(from[0] - x) / 2, (from[1] - y) / 2];
  const [u, v] = [cos * dx + sin * dy, -sin * dx + cos * dy];
  const grow = Math.max(1, Math.sqrt((u / rx) ** 2 + (v / ry) ** 2));
  [rx, ry] = [Math.abs(rx) * grow, Math.abs(ry) * grow];
  const left = (rx * ry) ** 2 - (rx * v) ** 2 - (ry * u) ** 2;
  const k = Math.sqrt(Math.max(0, left / ((rx * v) ** 2 + (ry * u) ** 2 || 1))) * (large === sweep ? -1 : 1);
  const [cu, cv] = [(k * rx * v) / ry, (-k * ry * u) / rx];
  const center = [cos * cu - sin * cv + (from[0] + x) / 2, sin * cu + cos * cv + (from[1] + y) / 2];
  const start = Math.atan2((v - cv) / ry, (u - cu) / rx);
  let sweepBy = Math.atan2((-v - cv) / ry, (-u - cu) / rx) - start;
  if (sweep && sweepBy < 0) sweepBy += Math.PI * 2;
  if (!sweep && sweepBy > 0) sweepBy -= Math.PI * 2;
  const n = Math.max(3, Math.ceil((Math.abs(sweepBy) * Math.max(rx, ry)) / STEP));
  return Array.from({ length: n }, (_, i) => {
    const a = start + (sweepBy * (i + 1)) / n;
    const [p, q] = [rx * Math.cos(a), ry * Math.sin(a)];
    return [center[0] + cos * p - sin * q, center[1] + sin * p + cos * q];
  });
}

const TAKES = { M: 2, L: 2, H: 1, V: 1, C: 6, S: 4, Q: 4, T: 2, A: 7, Z: 0 };
function numbersIn(text, isArc) {
  const all = [];
  let rest = text.replace(/^[\s,]+/, "");
  while (rest) {
    const isFlag = isArc && [3, 4].includes(all.length % 7);
    const [found] = rest.match(isFlag ? /^[01]/ : /^[-+]?(?:\d*\.\d+|\d+\.?)(?:e[-+]?\d+)?/i) ?? [];
    if (!found) throw new Error(`"${rest.slice(0, 12)}" isn't a number`);
    all.push(Number(found));
    rest = rest.slice(found.length).replace(/^[\s,]+/, "");
  }
  return all;
}
function parts(d) {
  const all = [];
  let points = [];
  let [at, control, last] = [[0, 0], null, ""];
  const finish = (closed) => {
    if (points.length > 1) all.push({ points, closed });
    points = [];
  };
  const curve = (...ends) => {
    const all = [at, ...ends];
    for (let i = 1; i <= 26; i++) {
      let row = all;
      while (row.length > 1) row = row.slice(1).map((p, j) => between(row[j], p, i / 26));
      points.push(row[0]);
    }
    at = ends.at(-1);
  };
  const line = (to) => {
    const n = Math.max(1, Math.ceil(distance(at, to) / STEP));
    for (let i = 1; i <= n; i++) points.push(between(at, to, i / n));
    at = to;
  };
  for (const [, name, rest] of d.matchAll(/([MLHVCSQTAZ])([^MLHVCSQTAZ]*)/gi)) {
    let command = name.toUpperCase();
    const isAbsolute = name === command;
    const numbers = numbersIn(rest, command === "A");
    const count = TAKES[command];
    const times = count ? Math.max(1, numbers.length / count) : 1;
    for (let time = 0; time < times; time++) {
      const i = time * count;
      const n = numbers.slice(i, i + count);
      if (n.length < count) throw new Error(`a path's ${name} has too few numbers`);
      const from = isAbsolute ? [0, 0] : at;
      const p = (j) => [n[j] + from[0], n[j + 1] + from[1]];
      const mirrored = (of) => (of.includes(last) ? [2 * at[0] - control[0], 2 * at[1] - control[1]] : at);
      if (command === "M") {
        finish(false);
        at = p(0);
        points = [at];
      } else {
        if (!points.length) points = [at];
        if (command === "L") line(p(0));
        if (command === "H") line([n[0] + from[0], at[1]]);
        if (command === "V") line([at[0], n[0] + from[1]]);
        if (command === "C") [control] = [p(2), curve(p(0), p(2), p(4))];
        if (command === "S") [control] = [p(0), curve(mirrored("CS"), p(0), p(2))];
        if (command === "Q") [control] = [p(0), curve(p(0), p(2))];
        if (command === "T") {
          control = mirrored("QT");
          curve(control, p(0));
        }
        if (command === "A") {
          points.push(...arc(at, [...n.slice(0, 5), ...p(5)]));
          at = p(5);
        }
        if (command === "Z") {
          const [start] = points;
          line(start);
          points.pop();
          finish(true);
          at = start;
        }
      }
      last = command;
      if (command === "M") command = "L";
    }
  }
  finish(false);
  return all;
}

function roundOf(get) {
  const [x, y, rx, ry] = [get("cx"), get("cy"), get("rx") ?? get("r"), get("ry") ?? get("r")].map((n) => Number(n ?? 0));
  return Array.from({ length: 72 }, (_, i) => [x + rx * Math.cos((i / 36) * Math.PI), y + ry * Math.sin((i / 36) * Math.PI)]);
}

function pathOf(tag, get) {
  const n = (name, otherwise = 0) => Number(get(name) ?? otherwise);
  if (tag === "path") return get("d");
  if (tag === "line") return `M${n("x1")} ${n("y1")}L${n("x2")} ${n("y2")}`;
  if (tag === "polyline" || tag === "polygon") return `M${get("points")}${tag === "polygon" ? "Z" : ""}`;
  const [x, y, w, h] = ["x", "y", "width", "height"].map((name) => n(name));
  const r = Math.min(n("rx", get("ry")), w / 2, h / 2);
  const corner = (dx, dy) => (r ? `a${r} ${r} 0 0 1 ${dx} ${dy}` : "");
  return `M${x + r} ${y}H${x + w - r}${corner(r, r)}V${y + h - r}${corner(-r, r)}H${x + r}${corner(-r, -r)}V${y + r}${corner(r, -r)}Z`;
}

const KINDS = ["ball", "flat", "line", "solid", "mark"];

function read(svg) {
  const box = svg.match(/viewBox=["']([^"']+)["']/)?.[1].trim().split(/[\s,]+/).map(Number);
  if (box?.join() !== "0,0,24,24") throw new Error('the SVG needs viewBox="0 0 24 24"');
  const wrong = svg.match(/<(g|use|text|image|mask|filter|style|defs|clipPath)\b|\b(transform|style)=/);
  if (wrong) throw new Error(`leave out ${wrong[0]}: use plain shapes`);
  const shapes = [];
  for (const [, tag, attributes] of svg.matchAll(/<(path|circle|ellipse|rect|line|polyline|polygon)\b([^>]*)>/g)) {
    const get = (name) => attributes.match(new RegExp(`(?:^|\\s)${name}=["']([^"']*)["']`))?.[1];
    const kind = get("class") ?? "line";
    if (!KINDS.includes(kind)) throw new Error(`class="${kind}" isn't one of ${KINDS.join(", ")}`);
    const isRound = tag === "circle" || tag === "ellipse";
    if (kind === "solid" || kind === "mark") {
      const fill = tag === "path" ? /(?:fill|clip)-rule=["']evenodd/.test(svg) : false;
      const d = isRound ? drawn(roundOf(get)) : pathOf(tag, get);
      shapes.push({ kind, parts: [], filled: `<path ${fill ? 'fill-rule="evenodd" ' : ""}d="${d}"/>` });
    } else shapes.push({ kind, parts: isRound ? [{ points: roundOf(get), closed: true }] : parts(pathOf(tag, get)) });
  }
  if (!shapes.length) throw new Error("there's no shape in it");
  return shapes;
}
function simplify(points, near = 0.012) {
  const keep = new Set([0, points.length - 1]);
  const todo = [[0, points.length - 1]];
  while (todo.length) {
    const [a, b] = todo.pop();
    const [p, q] = [points[a], points[b]];
    const long = distance(p, q);
    let [far, at] = [near, 0];
    for (let i = a + 1; i < b; i++) {
      const [x, y] = points[i];
      const off = long < 1e-6 ? distance(p, points[i]) : Math.abs((q[0] - p[0]) * (p[1] - y) - (p[0] - x) * (q[1] - p[1])) / long;
      if (off > far) [far, at] = [off, i];
    }
    if (at) {
      keep.add(at);
      todo.push([a, at], [at, b]);
    }
  }
  return points.filter((_, i) => keep.has(i));
}
const drawn = (points) => `M${simplify(points).map((p) => p.map(round).join(" ")).join("L")}Z`;

const extent = (points) => [0, 1].map((i) => [Math.min(...points.map((p) => p[i])), Math.max(...points.map((p) => p[i]))]);
const isShaded = (points) => extent(points).every(([from, to]) => to - from > SMALLEST_SHADED);

function outline({ points, closed }, cut) {
  const n = points.length;
  const twiceArea = points.reduce((sum, [x, y], i) => {
    const [u, v] = points[(i + 1) % n];
    return sum + x * v - u * y;
  }, 0);
  const outward = !closed || twiceArea > 0 ? 1 : -1;
  const along = [0];
  for (let i = 1; i < n; i++) along.push(along[i - 1] + distance(points[i - 1], points[i]));
  const taper = Math.min(cut.taper, along.at(-1) / 2.2);
  const toEnd = (d) => cut.end + (1 - cut.end) * Math.sin((Math.min(1, d / taper) * Math.PI) / 2);
  const [outer, inner] = [[], []];
  points.forEach((p, i) => {
    const a = points[closed ? (i + n - 1) % n : Math.max(0, i - 1)];
    const b = points[closed ? (i + 1) % n : Math.min(n - 1, i + 1)];
    const d = distance(a, b) || 1;
    const [tx, ty] = [(b[0] - a[0]) / d, (b[1] - a[1]) / d];
    const [nx, ny] = [ty * outward, -tx * outward];
    let width;
    if (closed) {
      width = cut.lightest + (cut.heaviest - cut.lightest) * smooth(-0.45, 0.9, -(nx * LIGHT_FROM_UPPER_LEFT[0] + ny * LIGHT_FROM_UPPER_LEFT[1]));
      if (!isShaded(points)) width *= 0.88;
    } else {
      width = cut.line * Math.min(toEnd(along[i]), toEnd(along.at(-1) - along[i]));
      width *= 0.76 + 0.5 * Math.abs(tx * LIGHT_FROM_UPPER_LEFT[1] - ty * LIGHT_FROM_UPPER_LEFT[0]);
    }
    outer.push([p[0] + (nx * width) / 2, p[1] + (ny * width) / 2]);
    inner.push([p[0] - (nx * width) / 2, p[1] - (ny * width) / 2]);
  });
  if (closed) return `<path fill-rule="evenodd" d="${drawn(outer)}${drawn(inner)}"/>`;
  const cap = (i) => `<circle cx="${round(points.at(i)[0])}" cy="${round(points.at(i)[1])}" r="${round(distance(outer.at(i), inner.at(i)) / 2)}"/>`;
  return `<path d="${drawn([...outer, ...inner.toReversed()])}"/>${cap(0)}${cap(-1)}`;
}
function shading(points, kind, cut, others) {
  const [[x0, x1], [y0, y1]] = extent(points);
  const dark = (x, y) => {
    if (kind === "flat") return smooth(0.5, 1.12, ((x - x0) / (x1 - x0)) * 0.72 + ((y - y0) / (y1 - y0)) * 0.42);
    const [u, v] = [((x - x0) / (x1 - x0)) * 2 - 1, ((y - y0) / (y1 - y0)) * 2 - 1];
    const towards = Math.sqrt(Math.max(0, 1 - u * u - v * v));
    return 1 - smooth(-0.12, 0.72, u * -0.5 + v * -0.52 + towards * 0.69);
  };
  const isCovered = (x, y) => others.some((p) => distance(p, [x, y]) < cut.line / 2 + 0.75);
  const [top, bottom] = [y0 + 1.2, y1 - 1.75];
  const rows = Math.max(1, Math.round((bottom - top) / cut.pitch));
  let d = "";
  for (let row = 0; row <= rows; row++) {
    const y = top + ((bottom - top) * row) / rows;
    const crossings = points.flatMap((p, i) => {
      const q = points[(i + 1) % points.length];
      return p[1] <= y === q[1] <= y ? [] : [p[0] + ((q[0] - p[0]) * (y - p[1])) / (q[1] - p[1])];
    });
    crossings.sort((a, b) => a - b);
    for (let i = 0; i + 1 < crossings.length; i += 2) {
      let [above, below] = [[], []];
      const flush = () => {
        if (above.length > 2) d += drawn([...above, ...below.reverse()]);
        [above, below] = [[], []];
      };
      for (let x = crossings[i] + 0.7; x <= crossings[i + 1]; x += 0.3) {
        const half = dark(x, y) * cut.pitch * cut.weight;
        if (half < 0.05 || isCovered(x, y)) flush();
        else {
          above.push([x, y - half]);
          below.push([x, y + half]);
        }
      }
      flush();
    }
  }
  return d && `<path d="${d}"/>`;
}
function lit(filled, isLarge) {
  const [pitch, most, until] = isLarge ? [1.5, 0.62, 0.42] : [2.9, 0.86, 0.02];
  let lines = "";
  for (let y = 1.2; y < 23; y += pitch) {
    const [above, below] = [[], []];
    for (let x = 0; x <= 24; x += 0.5) {
      const half = ((1 - smooth(isLarge ? -0.75 : -0.62, until, ((x + y - 24) / 12) * 0.62)) * most) / 2;
      if (half < 0.05) break;
      above.push([x, y - half]);
      below.push([x, y + half]);
    }
    if (above.length > 1) lines += drawn([...above, ...below.reverse()]);
  }
  return `<clipPath id="light"><path clip-rule="evenodd" d="M0 0H24V24H0Z${lines}"/></clipPath><g clip-path="url(#light)">${filled}</g>`;
}

export function engrave(svg, isLarge = false) {
  const cut = isLarge ? LARGE : SMALL;
  const shapes = read(svg);
  const marks = shapes.filter((s) => s.kind === "mark");
  const body = shapes.map(({ kind, parts, filled }, i) => {
    if (kind === "mark") return filled === marks[0].filled ? lit(marks.map((m) => m.filled).join(""), isLarge) : "";
    if (kind === "solid") return filled;
    const over = shapes.slice(i + 1).flatMap((s) => s.parts.flatMap((p) => p.points));
    return parts
      .map((part) => (kind !== "line" && part.closed && isShaded(part.points) ? shading(part.points, kind, cut, over) : "") + outline(part, cut))
      .join("");
  });
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor">${body.join("")}</svg>\n`;
}

if (import.meta.main) {
  const [from, to] = process.argv.slice(2).filter((a) => !a.startsWith("--"));
  if (!to) {
    console.error("node engrave.mjs plain.svg icon.svg [--large]");
    process.exit(2);
  }
  try {
    writeFileSync(to, engrave(readFileSync(from, "utf8"), process.argv.includes("--large")));
  } catch (error) {
    console.error(`${from}: ${error.message}`);
    process.exit(1);
  }
}
