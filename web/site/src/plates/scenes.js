import { ball, engraver, plain } from "../face.js";
import { agents } from "./agents.js";
import { devices } from "./devices.js";
import { emblems } from "./emblems.js";
import { pen } from "./pen.js";
import { programs } from "./programs.js";
import { threads } from "./threads.js";
import { tools } from "./tools.js";

const GROUND = "var(--band)";
const INK = "var(--on-band)";
const TURN = 2 * Math.PI;

const smooth = (u, v) => ball(u, v);
const banded = (u, v) => ball(u, v) + 0.02 * Math.sin(v * 15 + 1.2 * Math.sin(u * 2));
const pitted = (u, v) => {
  const pits = [[-0.4, -0.3, 0.2], [0.25, -0.5, 0.13], [0.1, 0.2, 0.24], [-0.45, 0.45, 0.14], [0.55, 0.2, 0.12]];
  return pits.reduce((h, [x, y, size]) => {
    const d = Math.hypot(u - x, v - y) / size;
    return h + 0.3 * size * (Math.exp(-(((d - 1) / 0.26) ** 2)) - Math.exp(-(d ** 4) * 2));
  }, ball(u, v));
};

const surfaces = { smooth, banded, pitted, face: plain };

export function plate(isLit, paint) {
  const c = pen(GROUND);
  const arc = (x, y, rx, ry, from = 0, to = TURN, width = 1.3) => {
    c.beginPath();
    c.ellipse(x, y, rx, ry, from, to);
    [c.strokeStyle, c.lineWidth] = [INK, width];
    c.stroke();
  };
  const shape = (points, colour) => {
    c.beginPath();
    points.forEach(([x, y], i) => (i ? c.lineTo(x, y) : c.moveTo(x, y)));
    c.closePath();
    c.fillStyle = colour;
    c.fill();
  };
  const body = (kind, x, y, r, { lids, gaze = [0, 0.01], on, ...options } = {}) => {
    if (on) options.surface = surfaces[on];
    const engraved = engraver(c, { kind, ground: GROUND, ink: INK, isLit, fine: r < 20 ? 2.4 : r < 40 ? 2.8 : 3.1, step: 3, ...options });
    engraved.measure(r);
    if (lids !== undefined) {
      engraved.look(gaze, lids);
      engraved.measure(r);
    }
    engraved.face(x, y);
  };
  const star = (x, y, size) => engraver(c, { kind: "moon", ground: GROUND, ink: INK }).star(x, y, size);
  const stars = (...all) => all.forEach(([x, y, size]) => star(x, y, size));
  paint({ c, arc, shape, body, star, stars, ...tools(c, { isLit, ground: GROUND, ink: INK }) });
  return c.svg();
}

const along = (x, y, rx, ry, turn) => [x + Math.cos(turn * TURN) * rx, y + Math.sin(turn * TURN) * ry];
const ASLEEP = -1.5;

export const scenes = {
  ...threads,
  ...agents,
  ...devices,
  ...programs,

  orrery: {
    size: [720, 420],
    paint({ arc, body, star }) {
      const at = [360, 206];
      const near = [214, 108];
      const far = [322, 176];
      arc(...at, ...far, Math.PI, TURN);
      arc(...at, ...near, Math.PI, TURN);
      body("sun", ...at, 58);
      arc(...at, ...near, 0, Math.PI);
      arc(...at, ...far, 0, Math.PI);

      const [px, py] = along(...at, ...near, 0.075);
      arc(px, py, 46, 15, Math.PI, TURN, 1);
      body("moon", px, py, 27, { surface: banded });
      arc(px, py, 46, 15, 0, Math.PI, 1);
      body("moon", px - 41, py + 7, 6, { surface: smooth });
      body("moon", px + 22, py + 13, 7, { surface: smooth });

      const [cx, cy] = along(...at, ...far, 0.84);
      arc(cx, cy, 37, 12, Math.PI, TURN, 1);
      body("moon", cx, cy, 21, { surface: pitted });
      arc(cx, cy, 37, 12, 0, Math.PI, 1);
      body("moon", cx + 34, cy + 5, 6, { surface: smooth });

      star(56, 46, 17);
      star(62, 334, 17);
      for (const [x, y, size] of [[20, 180, 5], [170, 30, 5], [214, 386, 6], [250, 60, 4], [704, 200, 6], [522, 392, 5], [660, 356, 7], [470, 60, 4], [96, 196, 4]]) star(x, y, size);
    },
  },

  eclipse: {
    size: [720, 196],
    paint({ body, star }) {
      const r = 40;
      const covers = { surface: smooth, light: [-0.86, -0.3, -0.18] };
      [[120, 47], [360, 13], [600, 0]].forEach(([x, off]) => {
        body("sun", x, 85, r, { lids: 0.2 });
        body("moon", x + off, 85 - off * 0.12, r + 0.6, covers);
      });
      for (const [x, y, size] of [[240, 34, 5], [236, 132, 4], [482, 40, 4], [478, 126, 6], [20, 30, 4], [702, 140, 4]]) star(x, y, size);
    },
  },

  phases: {
    size: [720, 196],
    paint({ body, star }) {
      const lights = [[0.2, 0, -0.98], [0.95, -0.1, -0.22], [0.98, -0.08, 0.16], [-0.3, -0.3, 0.9]];
      lights.forEach((light, at) => body("moon", 90 + at * 180, 85, 54, { light, lids: 0 }));
      for (const [x, y, size] of [[180, 40, 5], [184, 134, 4], [360, 30, 4], [356, 138, 6], [540, 42, 6], [544, 132, 4]]) star(x, y, size);
    },
  },

  waits: {
    size: [720, 210],
    paint({ body, star, line }) {
      const [from, to] = [214, 626];
      [[58, 0.75, 30], [152, ASLEEP, 1]].forEach(([y, lids, looks]) => {
        body("moon", 66, y, 38, { lids, gaze: [0.05, 0.02] });
        line([[from, y], [to, y]], 1);
        for (let i = 0; i < looks; i++) star(to - (i * (to - from)) / 29.5, y, looks > 1 ? 7 : 13);
      });
    },
  },

  suns: {
    size: [720, 266],
    paint({ body, star, arc }) {
      arc(360, 122, 230, 74, Math.PI, TURN);
      body("sun", 215, 116, 60, { lids: 0.3, gaze: [0.05, 0.015] });
      body("sun", 505, 116, 60, { lids: ASLEEP });
      arc(360, 122, 230, 74, 0.32 * Math.PI, 0.68 * Math.PI);
      for (const [x, y, size] of [[360, 100, 9], [60, 60, 5], [90, 190, 6], [650, 50, 6], [668, 180, 5]]) star(x, y, size);
    },
  },

  jar: {
    size: [720, 330],
    paint({ c, body, star, line, arc, shape }) {
      const [x, top, floor, half] = [360, 40, 268, 112];
      const dome = Array.from({ length: 41 }, (_, i) => {
        const angle = Math.PI + (i / 40) * Math.PI;
        return [x + Math.cos(angle) * half, top + half + Math.sin(angle) * half];
      });
      const glass = [[x - half, floor], ...dome, [x + half, floor]];
      body("moon", x, 176, 62, { lids: 0.15, gaze: [-0.05, 0.02] });
      line(glass, 1.8);
      line(glass.map(([a, b]) => [x + (a - x) * 0.955, b === floor ? b : b + 5]), 0.9);
      for (let i = 0; i < 9; i++) {
        const near = half * (0.9 - i * 0.022);
        const [from, to] = [Math.PI * (1.04 + i * 0.012), Math.PI * (1.36 - i * 0.02)];
        arc(x, top + half, near, near, from, to, 1);
        line([[x - near, top + half + 12], [x - near, top + half + 84 - i * 8]], 1);
      }
      body("moon", x, top - 9, 9, { surface: smooth });
      for (const [y, wide, tall] of [[floor, half + 16, 12], [floor + 12, half + 30, 16]]) {
        shape([[x - wide, y], [x + wide, y], [x + wide, y + tall], [x - wide, y + tall]], GROUND);
        line([[x - wide, y], [x + wide, y], [x + wide, y + tall], [x - wide, y + tall], [x - wide, y]], 1.5);
        for (let i = 0; i < wide * 2; i += 3.4) {
          const across = i / (wide * 2);
          const weight = Math.abs(across - 0.3) * 1.7;
          if (weight > 0.12) line([[x - wide + i, y + tall], [x - wide + i, y + tall - tall * Math.min(1, weight)]], 0.9);
        }
      }
      for (const [sx, sy, size] of [[120, 70, 8], [70, 170, 5], [180, 220, 6], [212, 60, 4], [600, 60, 6], [540, 160, 5], [650, 200, 8], [520, 250, 4], [100, 280, 4], [690, 100, 4]]) star(sx, sy, size);
      c.beginPath();
    },
  },

  pocket: {
    size: [720, 330],
    paint({ c, body, star, line, shape }) {
      const [x, y, wide, tall, round] = [270, 24, 180, 340, 28];
      const slab = (by, r) => {
        const corner = (cx, cy, from) => Array.from({ length: 13 }, (_, i) => {
          const angle = from + (i / 12) * (Math.PI / 2);
          return [cx + Math.cos(angle) * r, cy + Math.sin(angle) * r];
        });
        const [left, up, right, down] = [x + by, y + by, x + wide - by, y + tall - by];
        return [
          ...corner(right - r, up + r, -Math.PI / 2), ...corner(right - r, down - r, 0),
          ...corner(left + r, down - r, Math.PI / 2), ...corner(left + r, up + r, Math.PI),
        ];
      };
      const outline = (points, width) => line([...points, points[0]], width);
      const edge = slab(0, round);
      const side = edge.map(([a, b]) => [a + 13, b + 5]);
      shape(side, GROUND);
      outline(side, 1.5);
      for (let i = 0; i < 100; i++) line([[x + wide - 1, y + round + i * 3.3], [x + wide + 13, y + round + 4 + i * 3.3]], 1.6);
      shape(edge, GROUND);
      outline(edge, 1.8);
      const screen = slab(9, round - 8);
      c.save();
      c.beginPath();
      screen.forEach(([a, b], i) => (i ? c.lineTo(a, b) : c.moveTo(a, b)));
      c.clip();
      body("moon", x + wide / 2, 236, 118, { lids: 0.3, gaze: [0, 0.02] });
      for (const [sx, sy, size] of [[310, 92, 5], [402, 74, 7], [350, 66, 3]]) star(sx, sy, size);
      c.restore();
      outline(screen, 1.2);
      line([[x + wide / 2 - 18, y + 18], [x + wide / 2 + 18, y + 18]], 4);
      for (const [sx, sy, size] of [[90, 80, 8], [180, 190, 5], [60, 240, 6], [200, 50, 4], [560, 70, 5], [620, 180, 9], [530, 250, 5], [680, 90, 4]]) star(sx, sy, size);
    },
  },
};

export const engrave = (name, isLit) => plate(isLit, scenes[name].paint);

export const emblem = (is, isLit) => plate(isLit, emblems[is]);

export const waxing = (part, isLit) =>
  plate(isLit, ({ body }) => {
    const turn = (1 - part) * 0.62 * Math.PI;
    body("moon", 32, 32, 30, { light: [Math.sin(turn) - 0.3 * part, -0.12 - 0.18 * part, Math.cos(turn)], lids: 0.1, fine: 2.2, step: 2.5 });
  });

export const star = () => `<path fill="currentColor" d="M32 8C33.5 24 40 30.5 56 32C40 33.5 33.5 40 32 56C30.5 40 24 33.5 8 32C24 30.5 30.5 24 32 8Z"/>`;
