import { plain } from "../face.js";
import { ellipse, smooth, turned } from "./tools.js";

const TURN = 2 * Math.PI;

export const devices = {
  trumpet: {
    size: [720, 300],
    paint({ body, lathe, stars, star }) {
      body("sun", 210, 160, 82, { lids: 0.35, gaze: [0.07, -0.02] });
      lathe([520, 92], [286, 164], (t) => 7 + 66 * (1 - t) ** 3.2, { tilt: 0.34, cap: "open" });
      lathe([300, 160], [280, 166], [[0, 9], [0.5, 13], [1, 8]], { tilt: 0.3 });
      [[640, 40, 9], [676, 110, 12], [622, 156, 8], [590, 84, 7], [566, 40, 5], [684, 180, 5], [560, 124, 5]].forEach((at) => star(...at));
      stars([50, 50, 6], [350, 50, 5], [420, 250, 6], [560, 236, 5], [660, 250, 7], [50, 262, 5]);
    },
  },

  giant: {
    size: [720, 310],
    paint({ body, arc, stars }) {
      const [x, y] = [360, 150];
      const rings = [[236, 58], [250, 63], [264, 68]];
      for (const [rx, ry] of rings) arc(x, y, rx, ry, Math.PI, TURN, 1.1);
      body("moon", x, y, 104, { on: "banded" });
      for (const [rx, ry] of rings) arc(x, y, rx, ry, 0, Math.PI, 1.1);
      const on = (turn) => [x + Math.cos(turn * TURN) * 250, y + Math.sin(turn * TURN) * 63];
      body("moon", ...on(0.46), 46, { lids: 0.6, gaze: [0.05, 0.02] });
      body("moon", ...on(0.215), 54, { lids: 0.1, gaze: [0, 0.035] });
      body("moon", ...on(0.02), 42, { lids: -1.5 });
      stars([50, 40, 7], [180, 60, 5], [560, 50, 6], [670, 60, 4], [680, 240, 6], [120, 256, 5], [500, 270, 5], [40, 220, 4]);
    },
  },

  compass: {
    size: [720, 330],
    paint({ body, tube, line, hatch, stars, loop, fill, arc, lathe }) {
      const [x, y, r] = [360, 176, 116];
      loop(ellipse(x, 26, 15), 4.5);
      lathe([x, 40], [x, 62], [[0, 9], [0.4, 12], [0.6, 7], [1, 12]], { tilt: 0.2 });
      const dial = ellipse(x, y, r);
      fill(dial);
      tube(ellipse(x, y, r, r, { steps: 48 }).slice(0, -1), 10, { closed: true, raw: true });
      for (let i = 0; i < 72; i++) {
        const angle = (i / 72) * TURN;
        const from = i % 9 === 0 ? 88 : 96;
        line([[x + Math.cos(angle) * from, y + Math.sin(angle) * from], [x + Math.cos(angle) * 102, y + Math.sin(angle) * 102]], i % 9 === 0 ? 2 : 0.9);
      }
      loop(ellipse(x, y, 84), 0.8);
      const point = (turn, long, wide) => {
        const angle = turn * TURN;
        const tip = [x + Math.cos(angle) * long, y + Math.sin(angle) * long];
        for (const way of [1, -1]) {
          const side = [x + Math.cos(angle + (way * TURN) / 8) * wide, y + Math.sin(angle + (way * TURN) / 8) * wide];
          hatch([[x, y], tip, side], way > 0 ? 0.1 : 0.92, { gap: 2.6, outline: 1.1 });
        }
      };
      for (let i = 0; i < 4; i++) point(i / 4 + 0.125, 50, 13);
      for (let i = 0; i < 4; i++) point(i / 4, 76, 18);
      const lean = Math.atan2(92 - y, 610 - x);
      const needle = (way) => turned([[x, y - 8], [x + way * 94, y], [x, y + 8]], x, y, lean);
      fill(needle(1), "var(--on-band)");
      hatch(needle(-1), 0.9, { gap: 2.6 });
      body("moon", x, y, 8, { on: "smooth" });
      body("moon", 116, 108, 40, { on: "pitted" });
      body("moon", 158, 252, 32, { on: "smooth" });
      body("moon", 592, 262, 34, { on: "smooth" });
      arc(610, 92, 84, 22, Math.PI, TURN, 1.1);
      body("moon", 610, 92, 52, { on: "banded" });
      arc(610, 92, 84, 22, 0, Math.PI, 1.1);
      body("moon", 676, 108, 15, { lids: 0.2 });
      stars([50, 40, 6], [210, 50, 5], [60, 190, 5], [500, 40, 5], [520, 200, 5], [680, 200, 6], [70, 300, 4], [674, 306, 4]);
    },
  },

  key: {
    size: [720, 300],
    paint({ body, lathe, hatch, stars, fill, shape }) {
      hatch([[424, 156], [424, 206], [440, 206], [440, 190], [452, 190], [452, 206], [470, 206], [470, 156]], (px, py) => 0.95 - (py - 156) / 90, { lean: 1.57, gap: 3 });
      lathe([484, 150], [262, 150], [[0, 9], [0.04, 11], [0.08, 8.5], [0.74, 8.5], [0.75, 14], [0.79, 14], [0.8, 9], [0.84, 9], [0.85, 17], [0.9, 17], [0.91, 10], [1, 10]], { tilt: 0.16 });
      body("sun", 184, 150, 78, { lids: 0.2, gaze: [0.07, 0.01] });
      body("moon", 610, 150, 92, { on: "smooth" });
      const hole = [...ellipse(596, 134, 17, 17, { from: 0.32, to: 1.18, steps: 24 }), [612, 192], [580, 192]];
      const rim = [...ellipse(596, 134, 24, 24, { from: 0.32, to: 1.18, steps: 24 }), [622, 200], [570, 200]];
      fill(rim);
      hatch(rim, 0.95);
      shape(hole, "var(--on-band)");
      stars([44, 44, 6], [330, 60, 7], [420, 90, 5], [500, 46, 5], [330, 236, 5], [500, 250, 6], [40, 260, 4], [690, 40, 5], [694, 262, 5]);
    },
  },

  gears: {
    size: [720, 330],
    paint({ body, hatch, stars, loop, fill }) {
      const gear = (x, y, teeth, turn, face) => {
        const r = teeth * 5.6;
        const edge = [];
        for (let i = 0; i < teeth; i++) {
          for (const [at, far] of [[-0.32, -8], [-0.17, 9], [0.17, 9], [0.32, -8]]) {
            const angle = ((i + at) / teeth + turn) * TURN;
            edge.push([x + Math.cos(angle) * (r + far), y + Math.sin(angle) * (r + far)]);
          }
        }
        const under = edge.map(([a, b]) => [a + 6, b + 8]);
        hatch(under, 0.08, { gap: 2.7 });
        hatch(edge, (a, b) => 0.78 - ((a - x) * 0.5 + (b - y) * 0.4) / r / 2.2, { gap: 3 });
        const well = ellipse(x, y, r * 0.74);
        fill(well);
        hatch(well, 0.3, { gap: 2.7 });
        const web = ellipse(x + 3, y + 4, r * 0.74 - 5);
        fill(web);
        hatch(web, 0.88);
        loop(well, 1.3);
        face(r);
      };
      gear(232, 168, 20, 0, (r) => body("moon", 232, 168, r * 0.56, { surface: plain, lids: 0.2, gaze: [0.05, 0.02] }));
      gear(416, 190, 13, 0.0345, (r) => body("moon", 416, 190, r * 0.5, { on: "banded" }));
      gear(534, 116, 12, 0.0075, (r) => body("moon", 534, 116, r * 0.5, { on: "pitted" }));
      stars([50, 50, 6], [60, 280, 5], [390, 60, 7], [440, 40, 4], [650, 50, 5], [650, 220, 7], [560, 270, 5], [330, 300, 4]);
    },
  },

  cart: {
    size: [720, 330],
    paint({ body, hatch, tube, line, stars, swell, fill, loop }) {
      tube([[430, 226], [500, 212], [566, 176], [636, 156]], 5);
      body("sun", 344, 132, 74, { lids: 0.55, gaze: [0.06, 0.03] });
      const bed = [[222, 158], [470, 158], [446, 232], [250, 232]];
      for (let i = 0; i < 3; i++) {
        const [from, to] = [i / 3, (i + 1) / 3];
        const on = (t) => [[222 + 28 * t, 158 + 74 * t], [470 - 24 * t, 158 + 74 * t]];
        hatch([...on(from), ...on(to).reverse()], (x, y) => 0.92 - i * 0.16 - 0.22 * Math.abs(Math.sin(x / 23 + i * 2 + y)), { gap: 3 });
      }
      loop(bed, 1.8);
      tube([[262, 152], [276, 238]], 5, { cut: true });
      tube([[430, 152], [420, 238]], 5, { cut: true });
      const [x, y, r] = [346, 246, 56];
      for (let i = 0; i < 8; i++) {
        const angle = (i / 8) * TURN + 0.2;
        tube([[x, y], [x + Math.cos(angle) * r, y + Math.sin(angle) * r]], 3.4, { cut: true, outline: 1.1 });
      }
      tube(ellipse(x, y, r, r, { steps: 40 }).slice(0, -1), 6.5, { closed: true, raw: true });
      body("moon", x, y, 12, { on: "smooth" });
      for (let i = 0; i < 4; i++) {
        swell(Array.from({ length: 90 }, (_, j) => {
          const px = 60 + i * 34 + (j / 89) * (600 - i * 68);
          return [px, 309 + i * 4, 0, Math.abs(Math.sin(px / 37 + i * 1.7)) * 1.2];
        }));
      }
      for (const [from, to, py] of [[90, 176, 190], [60, 160, 222], [110, 190, 254]]) line([[from, py], [to, py]], 1.5);
      stars([60, 60, 7], [180, 40, 5], [120, 130, 4], [500, 60, 6], [600, 90, 5], [670, 40, 7], [670, 220, 5], [540, 260, 4]);
    },
  },

  bait: {
    size: [720, 320],
    paint({ body, tube, line, stars, star, shape }) {
      line([[470, 0], [470, 84]], 1.4);
      const bend = [[470, 90], [470, 150], [470, 206], [452, 240], [418, 248], [386, 228], [380, 186]];
      tube(bend, (t) => 5 - 2.4 * t);
      shape([[379, 160], [376, 192], [398, 200]], "var(--on-band)");
      const eye = smooth([[470, 76], [477, 84], [470, 92], [463, 84]], { closed: true });
      tube(eye, 2.2, { closed: true, raw: true });
      star(428, 206, 38);
      body("moon", 200, 164, 116, { lids: 0.95, gaze: [0.085, 0.03] });
      stars([40, 40, 6], [350, 50, 5], [560, 70, 7], [640, 40, 4], [600, 180, 5], [670, 240, 7], [540, 280, 5], [340, 296, 4], [40, 290, 5]);
    },
  },
};
