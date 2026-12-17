import { weigh } from "../face.js";

const TURN = 2 * Math.PI;
const LIGHT = [-0.52, -0.42, 0.74];
const THIN = 0.2;

const lit = (x, y, z) => Math.max(0, x * LIGHT[0] + y * LIGHT[1] + z * LIGHT[2]);
const clamp = (n, from, to) => Math.min(to, Math.max(from, n));

export const ellipse = (x, y, rx, ry = rx, { from = 0, to = 1, lean = 0, steps = 40 } = {}) =>
  Array.from({ length: steps + 1 }, (_, i) => {
    const angle = (from + ((to - from) * i) / steps) * TURN;
    const [a, b] = [Math.cos(angle) * rx, Math.sin(angle) * ry];
    return [x + a * Math.cos(lean) - b * Math.sin(lean), y + a * Math.sin(lean) + b * Math.cos(lean)];
  });

export const turned = (points, x, y, lean) =>
  points.map(([a, b]) => [x + (a - x) * Math.cos(lean) - (b - y) * Math.sin(lean), y + (a - x) * Math.sin(lean) + (b - y) * Math.cos(lean)]);

export function smooth(points, { closed = false, apart = 4 } = {}) {
  const at = (i) => (closed ? points[(i + points.length) % points.length] : points[clamp(i, 0, points.length - 1)]);
  const out = [];
  for (let i = 0; i < points.length - (closed ? 0 : 1); i++) {
    const [a, b, d, e] = [at(i - 1), at(i), at(i + 1), at(i + 2)];
    const steps = Math.max(2, Math.ceil(Math.hypot(d[0] - b[0], d[1] - b[1]) / apart));
    for (let j = 0; j < steps; j++) {
      const t = j / steps;
      const on = (k) =>
        0.5 * (2 * b[k] + (d[k] - a[k]) * t + (2 * a[k] - 5 * b[k] + 4 * d[k] - e[k]) * t * t + (3 * b[k] - a[k] - 3 * d[k] + e[k]) * t ** 3);
      out.push([on(0), on(1)]);
    }
  }
  if (!closed) out.push(points.at(-1));
  return out;
}

const between = (profile) => (t) => {
  const next = profile.findIndex(([at]) => at > t);
  if (next < 0) return profile.at(-1)[1];
  if (next === 0) return profile[0][1];
  const [[from, a], [to, b]] = [profile[next - 1], profile[next]];
  return a + ((b - a) * (t - from)) / (to - from);
};

export function tools(c, { isLit, ground, ink }) {
  const trace = (points) => points.forEach(([x, y], i) => (i ? c.lineTo(x, y) : c.moveTo(x, y)));
  const fill = (points, colour = ground) => {
    c.beginPath();
    trace(points);
    c.closePath();
    c.fillStyle = colour;
    c.fill();
  };
  const line = (points, width = 1.3, colour = ink) => {
    c.beginPath();
    trace(points);
    [c.strokeStyle, c.lineWidth] = [colour, width];
    c.stroke();
  };
  const loop = (points, width, colour) => line([...points, points[0]], width, colour);
  const inside = (points, paint) => {
    c.save();
    c.beginPath();
    trace(points);
    c.closePath();
    c.clip();
    paint();
    c.restore();
  };

  const [sheet, pencil] = isLit ? [ink, ground] : [ground, ink];

  function swell(points, colour = ink) {
    let run = [];
    const end = () => {
      if (run.length > 1) fill([...run.map(([x, y, a, b]) => [x - a, y - b]), ...run.reverse().map(([x, y, a, b]) => [x + a, y + b])], colour);
      run = [];
    };
    for (const point of points) {
      if (point && Math.hypot(point[2], point[3]) >= THIN) run.push(point);
      else end();
    }
    end();
  }

  function lathe(from, to, shape, { tilt = 0.2, gap = 3.1, cap = "closed", capGap = gap, outline = 1.4, grain, dim = 0 } = {}) {
    const radius = typeof shape === "function" ? shape : typeof shape === "number" ? () => shape : between(shape);
    const long = Math.hypot(to[0] - from[0], to[1] - from[1]);
    const d = [(to[0] - from[0]) / long, (to[1] - from[1]) / long];
    const p = [d[1], -d[0]];
    const flat = Math.sqrt(1 - tilt * tilt);
    const on = (s, across, near) => [from[0] + d[0] * (s + near * tilt) + p[0] * across, from[1] + d[1] * (s + near * tilt) + p[1] * across];
    const ring = (s, start, end) => {
      const r = radius(s / long);
      return Array.from({ length: 25 }, (_, i) => {
        const angle = (start + ((end - start) * i) / 24) * TURN;
        return on(s, r * Math.cos(angle), r * Math.sin(angle));
      });
    };
    const count = Math.max(2, Math.round(long / 3));
    const side = (way) => Array.from({ length: count + 1 }, (_, i) => on((i / count) * long, way * radius(i / count), 0));
    const edge = [...side(1), ...ring(long, 0, 0.5), ...side(-1).reverse(), ...ring(0, 0.5, 1)];
    fill(edge);
    for (let s = gap / 2; s < long; s += gap) {
      const r = radius(s / long);
      const slope = (radius(Math.min(1, (s + 0.5) / long)) - radius(Math.max(0, (s - 0.5) / long))) * 1;
      const steps = Math.max(6, Math.ceil((r * Math.PI) / 5));
      swell(
        Array.from({ length: steps + 1 }, (_, i) => {
          const angle = (i / steps) * Math.PI;
          const [across, near] = [Math.cos(angle), Math.sin(angle)];
          const z = near * flat + slope * tilt;
          if (z < 0) return null;
          const along = near * tilt - slope * flat;
          const size = Math.hypot(1, slope);
          const bright = lit((p[0] * across + d[0] * along) / size, (p[1] * across + d[1] * along) / size, z / size);
          const half = (weigh(clamp(bright - dim + (grain?.(s, across) ?? 0), 0, 1), isLit) * gap) / 2;
          const [x, y] = on(s, r * across, r * near);
          return [x, y, d[0] * half, d[1] * half];
        }),
      );
    }
    loop(edge, outline);
    const mouth = ring(0, 0, 1);
    if (cap === "none") return;
    if (cap === "open") hatch(mouth, 0.05, { lean: Math.atan2(p[1], p[0]) + 0.5, gap: 2.8, outline });
    else hatch(mouth, clamp(lit(-d[0] * flat, -d[1] * flat, tilt) + 0.12, 0, 0.92), { lean: Math.atan2(p[1], p[0]), gap: capGap, outline });
  }

  const paper = (points, dark, { outline = 1.4, ...options } = {}) => {
    fill(points, sheet);
    hatch(points, dark, { ...options, outline: 0, clear: false, weight: (n) => Math.min(0.9, n), colour: pencil });
    if (outline) loop(points, outline, pencil);
  };

  function hatch(points, bright, { lean = 0, gap = 3.1, outline = 1.4, step = 6, clear = true, weight = (n) => weigh(n, isLit), colour = ink } = {}) {
    if (clear) fill(points);
    const tone = typeof bright === "function" ? bright : () => bright;
    const [cos, sin] = [Math.cos(lean), Math.sin(lean)];
    const laid = points.map(([x, y]) => [x * cos + y * sin, y * cos - x * sin]);
    const back = (a, b) => [a * cos - b * sin, a * sin + b * cos];
    const highs = laid.map(([, b]) => b);
    for (let b = Math.min(...highs) + gap / 2; b < Math.max(...highs); b += gap) {
      const cuts = [];
      laid.forEach(([x, y], i) => {
        const [nx, ny] = laid[(i + 1) % laid.length];
        if (y <= b !== ny <= b) cuts.push(x + ((nx - x) * (b - y)) / (ny - y));
      });
      cuts.sort((one, other) => one - other);
      for (let i = 0; i + 1 < cuts.length; i += 2) {
        const [start, end] = [cuts[i], cuts[i + 1]];
        const steps = typeof bright === "function" ? Math.max(1, Math.ceil((end - start) / step)) : 1;
        swell(
          Array.from({ length: steps + 1 }, (_, j) => {
            const [x, y] = back(start + ((end - start) * j) / steps, b);
            const half = (weight(clamp(tone(x, y), 0, 1)) * gap) / 2;
            return [x, y, -sin * half, cos * half];
          }),
          colour,
        );
      }
    }
    if (outline) loop(points, outline);
  }

  function tube(points, thick, { closed = false, twist = 0, outline = 1.3, gap = 2.7, cut = false, raw = false } = {}) {
    const path = raw ? points : smooth(points, { closed, apart: 5 });
    const last = path.length - 1;
    const radius = typeof thick === "function" ? thick : () => thick;
    const spine = path.map(([x, y], i) => {
      const before = path[closed ? (i + last) % path.length : Math.max(0, i - 1)];
      const after = path[closed ? (i + 1) % path.length : Math.min(last, i + 1)];
      const size = Math.hypot(after[0] - before[0], after[1] - before[1]) || 1;
      return { x, y, r: radius(i / last), n: [-(after[1] - before[1]) / size, (after[0] - before[0]) / size] };
    });
    if (closed) spine.push(spine[0]);
    const off = (across) => spine.map(({ x, y, r, n }) => [x + n[0] * r * across, y + n[1] * r * across]);
    const [one, other] = [off(1), off(-1)];
    const tip = ({ x, y, r, n }, way) => (cut ? [] : ellipse(x, y, r, r, { from: 0, to: 0.5 * way, lean: Math.atan2(n[1], n[0]), steps: 8 }));
    const edge = closed ? [...one, ...other.toReversed()] : [...one, ...tip(spine.at(-1), -1), ...other.toReversed(), ...tip(spine[0], 1).reverse().slice(0)];
    fill(edge);
    const most = Math.max(...spine.map(({ r }) => r));
    if (twist) {
      for (let i = 0; i + twist < spine.length; i += twist) {
        const strand = [-1, -0.6, 0, 0.6, 1].map((across, j) => {
          const { x, y, r, n } = spine[Math.min(spine.length - 1, i + Math.round((j / 4) * twist))];
          return [x + n[0] * r * across, y + n[1] * r * across];
        });
        line(strand, 1);
      }
    } else if (most > 2) {
      const count = Math.max(3, Math.round((2 * most) / gap));
      for (let k = 0; k < count; k++) {
        const across = -1 + (2 * k + 1) / count;
        const up = Math.sqrt(1 - across * across);
        swell(
          spine.map(({ x, y, r, n }) => {
            const half = (weigh(lit(n[0] * across, n[1] * across, up), isLit) * r) / count;
            return [x + n[0] * r * across, y + n[1] * r * across, n[0] * half, n[1] * half];
          }),
        );
      }
    }
    if (closed) for (const way of [one, other]) line(way, outline);
    else loop(edge, outline);
  }

  function sea(from, to, { left = 0, right = 720, first = 5, grow = 1.13, clear = true } = {}) {
    let gap = first;
    for (let y = from, row = 0; y < to; y += gap, gap *= grow, row++) {
      const [long, tall] = [16 + gap * 4.5, gap * 0.3];
      const crest = (x) => y + tall * Math.sin((x / long) * TURN + row * 2.1) + tall * 0.4 * Math.sin((x / long) * 2.7 * TURN + row);
      const points = Array.from({ length: Math.ceil((right - left) / 6) + 1 }, (_, i) => left + i * 6);
      if (clear) fill([...points.map((x) => [x, crest(x)]), [right, y + gap * 3], [left, y + gap * 3]]);
      const depth = (x) => gap * 0.2 * (0.5 + 0.5 * Math.sin((x / long) * TURN + row * 2.1 + 1.2)) * (0.55 + 0.45 * Math.sin(x / 47 + row * 1.7));
      swell(points.map((x) => [x, crest(x), 0, Math.max(0.35, depth(x))]));
      for (const x of points) if ((x * 7 + row * 131) % 29 < 3 && gap > 7) line([[x, crest(x) + gap * 0.45], [x + gap * 1.6, crest(x + gap * 1.6) + gap * 0.45]], 0.8);
    }
  }

  return { fill, line, loop, inside, swell, lathe, hatch, paper, tube, sea, pencil };
}
