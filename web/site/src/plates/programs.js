import { ellipse, smooth } from "./tools.js";

const TURN = 2 * Math.PI;
const DARK = "var(--on-band)";

const scattered = (count, seed, [left, top, right, bottom]) => {
  let n = seed;
  const next = () => (n = (n * 16807) % 2147483647) / 2147483647;
  return Array.from({ length: count }, () => [left + next() * (right - left), top + next() * (bottom - top), 2.4 + next() * 4]);
};

export const programs = {
  window: {
    size: [720, 340],
    paint({ body, hatch, lathe, inside, stars, loop, fill }) {
      const arch = (by) => [[500 - by, 292], ...ellipse(360, 150, 140 - by, 126 - by, { from: 1, to: 0.5, steps: 30 }), [220 + by, 292]];
      hatch(arch(0), (x) => 0.92 - (x - 220) / 420, { lean: 1.57 });
      hatch(arch(14), 0.12, { lean: 1.57, gap: 2.7 });
      const view = arch(20);
      inside(view, () => {
        fill(view);
        body("moon", 384, 208, 96, { lids: 0.4, gaze: [-0.06, 0.02] });
        stars([262, 120, 8], [300, 80, 5], [270, 220, 5], [340, 60, 4], [440, 84, 6], [472, 150, 4], [250, 170, 4]);
      });
      loop(view, 1.4);
      hatch([[355, 44], [365, 44], [365, 292], [355, 292]], (x) => 1.1 - (x - 355) / 12, { gap: 2.6 });
      hatch([[240, 159], [480, 159], [480, 168], [240, 168]], (_, y) => 1 - (y - 159) / 10, { gap: 2.4 });
      lathe([196, 302], [524, 302], 11, { tilt: 0.08 });
      stars([60, 60, 6], [140, 130, 5], [90, 240, 7], [600, 70, 7], [650, 170, 5], [590, 250, 5], [680, 290, 4], [40, 310, 4]);
    },
  },

  lantern: {
    size: [720, 340],
    paint({ body, lathe, tube, stars, line }) {
      tube(ellipse(360, 36, 22, 22, { steps: 26 }).slice(0, -1), 3.6, { closed: true, raw: true });
      for (const x of [324, 396]) tube([[x, 112], [x, 268]], 3.4, { cut: true });
      body("sun", 360, 188, 42, { lids: 0.1, gaze: [0, 0.03] });
      lathe([360, 264], [360, 282], [[0, 74], [0.3, 78], [0.6, 74], [1, 82]], { tilt: 0.2 });
      for (const x of [288, 432]) tube([[x, 108], [x, 262]], 4.2, { cut: true });
      lathe([360, 54], [360, 112], [[0, 13], [0.14, 13], [0.16, 22], [0.3, 27], [0.55, 40], [0.82, 72], [0.84, 80], [1, 80]], { tilt: 0.2 });
      for (const [turn, far] of [[0.02, 1], [0.07, 0.8], [0.93, 0.8], [0.98, 1], [0.43, 0.8], [0.48, 1], [0.52, 1], [0.57, 0.8]]) {
        const [cos, sin] = [Math.cos(turn * TURN), Math.sin(turn * TURN)];
        line([[360 + cos * 104, 188 + sin * 104], [360 + cos * (104 + 90 * far), 188 + sin * (104 + 90 * far)]], 1.2);
      }
      stars([70, 60, 7], [180, 90, 5], [110, 270, 6], [230, 40, 4], [500, 50, 5], [600, 90, 7], [650, 250, 5], [540, 290, 4]);
    },
  },

  hourglass: {
    size: [720, 330],
    paint({ lathe, tube, stars, star, line, body }) {
      const [x, half] = [360, 58];
      lathe([x, 284], [x, 302], [[0, 76], [0.4, 82], [1, 82]], { tilt: 0.2 });
      const bulb = (way) => smooth([[x + way * 6, 166], [x + way * 16, 146], [x + way * half, 108], [x + way * half, 62], [x + way * half, 52]], { apart: 5 });
      const other = (way) => bulb(way).map(([a, b]) => [a, 332 - b]);
      for (const way of [1, -1]) {
        line(bulb(way), 1.7);
        line(other(way), 1.7);
      }
      for (let i = 0; i < 6; i++) {
        line(bulb(-1).slice(10, 20 - i).map(([a, b]) => [a + 5 + i * 3.2, b]), 0.9);
        line(other(-1).slice(10, 20 - i).map(([a, b]) => [a + 5 + i * 3.2, b]), 0.9);
      }
      body("moon", x + 4, 96, 36, { lids: -1.5 });
      const heap = [[318, 274], [334, 276], [350, 277], [367, 277], [384, 276], [401, 273], [326, 261], [342, 263], [359, 264], [376, 263], [393, 260], [351, 250], [368, 250], [360, 238], [336, 250], [384, 248]];
      heap.forEach(([a, b], i) => star(a, b, 8 - (i % 3)));
      for (const [i, b] of [152, 172, 190, 208, 222].entries()) star(x + [0, 0, 1, -1, 0][i], b, 4);
      for (const way of [1, -1]) tube([[x + way * 72, 36], [x + way * 72, 282]], (t) => 4 + 2.4 * Math.sin(t * Math.PI * 5) ** 2, { cut: true });
      lathe([x, 26], [x, 44], [[0, 82], [0.6, 82], [1, 76]], { tilt: 0.2 });
      stars([80, 60, 6], [180, 130, 7], [110, 260, 5], [240, 60, 4], [500, 60, 5], [560, 170, 7], [640, 70, 6], [620, 280, 4]);
    },
  },


  wheel: {
    size: [720, 330],
    paint({ body, lathe, tube, hatch, line, stars }) {
      const [x, y] = [360, 128];
      lathe([x, 236], [x, 312], [[0, 26], [0.5, 20], [0.75, 24], [1, 66]], { tilt: 0.16 });
      lathe([x, 214], [x, 238], [[0, 138], [0.6, 138], [1, 126]], { tilt: 0.16 });
      body("moon", x, y, 94, { lids: 0.4, gaze: [0.07, 0.03] });
      for (const turn of [0, 1, 2]) line([[x - 176 - turn * 13, 214 - turn * 5], [x - 168 - turn * 13, 232], [x - 148 - turn * 13, 248 + turn * 5]], 1.5 - turn * 0.3);
      hatch([[x + 98, 118], [x + 122, 102], [x + 134, 118], [x + 110, 134]], 0.35, { lean: 0.5, gap: 2.7 });
      tube([[x + 124, 114], [x + 236, 50]], (t) => 6 + 3 * Math.sin(t * Math.PI), { cut: true });
      stars([70, 70, 6], [150, 40, 4], [120, 190, 5], [210, 110, 6], [60, 280, 6], [520, 190, 5], [640, 60, 7], [600, 270, 6], [660, 180, 4]);
    },
  },

  glass: {
    size: [720, 320],
    paint({ body, inside, tube, lathe, fill, stars, line }) {
      const [x, y, r] = [330, 146, 112];
      const away = scattered(70, 11, [14, 14, 706, 306]).filter(([a, b]) => Math.hypot(a - x, b - y) > r + 22 && Math.abs((a - x) * 0.7 - (b - y) * 0.71) / 1 + (a > x && b > y ? 0 : 99) > 26);
      stars(...away);
      const lens = ellipse(x, y, r);
      inside(lens, () => {
        fill(lens);
        body("moon", x + 6, y + 6, 84, { lids: 0.75, gaze: [0, 0.01] });
        stars([x - 88, y - 44, 9], [x + 78, y - 72, 7], [x - 62, y + 84, 7]);
      });
      line(ellipse(x, y, r - 14, r - 14, { from: 0.54, to: 0.7 }), 1.6);
      line(ellipse(x, y, r - 20, r - 20, { from: 0.57, to: 0.66 }), 1.2);
      lathe([x + 150, y + 150], [x + 84, y + 84], [[0, 15], [0.1, 17], [0.75, 11], [0.8, 14], [0.9, 14], [1, 9]], { tilt: 0.3 });
      tube(ellipse(x, y, r, r, { steps: 56 }).slice(0, -1), 9, { closed: true, raw: true });
    },
  },

  sentry: {
    size: [720, 340],
    paint({ body, inside, hatch, line, loop, fill, star, stars, lathe }) {
      const [x, top, floor] = [360, 122, 304];
      const front = [[x - 96, top], [x + 96, top], [x + 96, floor], [x - 96, floor]];
      const side = [[x + 96, top], [x + 128, top - 14], [x + 128, floor - 14], [x + 96, floor]];
      hatch(side, 0.16, { lean: 1.2 });
      fill(front);
      inside(front, () => {
        for (let y = top - 116; y < floor; y += 58) {
          hatch([[x - 96, y + 96], [x, y], [x + 96, y + 96], [x + 96, y + 125], [x, y + 29], [x - 96, y + 125]], 0.1, { gap: 2.7, outline: 1.2 });
        }
      });
      loop(front, 1.8);
      const door = [...ellipse(x, 196, 70, 62, { from: 0.5, to: 1, steps: 30 }), [x + 70, floor], [x - 70, floor]];
      hatch(door, 0.06, { gap: 2.7, lean: 0.5 });
      inside(door, () => body("moon", x, 236, 62, { lids: 0.35, gaze: [-0.06, 0.01] }));
      loop(door, 2);
      hatch([[x + 114, top + 2], [x + 146, top - 14], [x + 32, 34], [x, 40]], 0.2, { lean: 0.7 });
      hatch([[x - 114, top + 2], [x + 114, top + 2], [x, 40]], (at) => 0.92 - Math.abs(at - x + 30) / 260, { lean: 0.02, outline: 1.8 });
      star(x, 20, 15);
      lathe([x - 112, floor + 2], [x + 140, floor + 2], [[0, 11], [1, 11]], { tilt: 0.12 });
      line([[x - 96, 176], [x - 150, 176]], 2.6);
      line([[x - 146, 176], [x - 146, 192]], 1.3);
      star(x - 146, 210, 19);
      line([[40, 316], [236, 316]], 1.2);
      line([[512, 316], [680, 316]], 1.2);
      stars([70, 70, 7], [150, 130, 5], [90, 230, 5], [240, 60, 5], [500, 60, 6], [590, 130, 7], [660, 60, 5], [560, 240, 5], [650, 250, 6]);
    },
  },

  dovecote: {
    size: [720, 340],
    paint({ body, inside, hatch, loop, fill, tube, stars, star, line }) {
      const [x, top, floor, half] = [348, 104, 286, 152];
      const front = [[x - half, top], [x + half, top], [x + half, floor], [x - half, floor]];
      const side = [[x + half, top], [x + half + 34, top - 16], [x + half + 34, floor - 16], [x + half, floor]];
      tube([[x + 10, floor - 4], [x + 10, 334]], 13, { cut: true });
      hatch(side, 0.3, { lean: 1.2 });
      fill(front);
      hatch(front, (at) => 0.97 - Math.max(0, at - x + half) / 1100, { gap: 7, lean: 0.01, outline: 1.8 });
      const homes = [
        [-98, 0, { lids: 0.35, gaze: [-0.07, 0.01] }], [0, 0, { lids: -1.5 }], [98, 0, { lids: 0.1, gaze: [0.06, 0.03] }],
        [-98, 1, { lids: -1.5 }], [0, 1], [98, 1, { lids: 0.4, gaze: [-0.06, -0.04] }],
      ];
      for (const [across, down, looks] of homes) {
        const [hx, hy] = [x + across, top + 46 + down * 88];
        const round = (r) => ellipse(hx, hy, r, r, { steps: 44 }).slice(0, -1);
        fill(round(42));
        loop(round(42), 1.2);
        if (looks) inside(round(37), () => body("moon", hx, hy + 5, 37, looks));
        else hatch(round(37), 0.12, { lean: 0.6, gap: 2.6 });
        loop(round(37), 1.8);
      }
      hatch([[x + half + 14, top + 4], [x + half + 50, top - 14], [x + 38, 12], [x, 20]], 0.25, { lean: 0.7 });
      hatch([[x - half - 16, top + 4], [x + half + 16, top + 4], [x, 20]], (at) => 0.92 - Math.abs(at - x + 40) / 380, { lean: 0.02, outline: 1.8 });
      hatch([[x - half - 12, floor], [x + half + 10, floor], [x + half + 10, floor + 12], [x - half - 12, floor + 12]], (at) => 0.95 - (at - x + half) / 420, { gap: 2.6, outline: 1.6 });
      star(598, 110, 15);
      line([[40, 332], [306, 332]], 1.2);
      line([[416, 332], [680, 332]], 1.2);
      stars([70, 70, 7], [140, 150, 5], [90, 250, 6], [190, 40, 4], [520, 40, 5], [660, 60, 7], [620, 220, 6], [680, 180, 4], [570, 290, 4]);
    },
  },

  telescope: {
    size: [720, 330],
    paint({ body, lathe, tube, stars, fill, hatch, loop }) {
      const legs = [[344, 318], [424, 324], [494, 316]];
      for (const foot of legs) tube([[414, 146], foot], 5, { cut: true, outline: 1.2 });
      body("moon", 190, 226, 80, { lids: 0.3, gaze: [0.09, -0.06] });
      lathe([318, 180], [272, 200], [[0, 9], [0.75, 9], [0.8, 14], [1, 14]], { tilt: 0.16 });
      lathe([410, 138], [312, 182], 17, { tilt: 0.16 });
      lathe([548, 76], [400, 142], [[0, 34], [0.12, 34], [0.14, 28], [1, 26]], { tilt: 0.3, cap: "open" });
      const pivot = ellipse(414, 146, 12);
      fill(pivot);
      hatch(pivot, 0.6);
      loop(ellipse(414, 146, 4), 1.2);
      stars([640, 44, 15], [70, 60, 6], [150, 104, 4], [250, 50, 7], [380, 40, 4], [580, 190, 6], [660, 150, 5], [620, 280, 8], [60, 290, 5]);
    },
  },

  puppet: {
    size: [720, 340],
    paint({ body, lathe, line, star, stars }) {
      const [x, y, r] = [360, 226, 88];
      const strings = [[[250, 44], [x - 62, y - 62]], [[470, 44], [x + 62, y - 62]], [[214, 44], [212, 198]], [[506, 44], [508, 166]]];
      for (const string of strings) line(string, 1.2);
      body("moon", x, y, r, { lids: 0.4, gaze: [0, -0.02] });
      star(212, 214, 16);
      star(508, 182, 16);
      lathe([200, 40], [520, 40], [[0, 8], [0.03, 11], [0.06, 8], [0.94, 8], [0.97, 11], [1, 8]], { tilt: 0.12 });
      lathe([330, 14], [390, 66], 9, { tilt: 0.2 });
      stars([80, 70, 7], [130, 190, 5], [60, 280, 5], [270, 120, 4], [600, 90, 6], [650, 230, 8], [570, 300, 4], [450, 120, 4]);
    },
  },

  clockwork: {
    size: [720, 340],
    paint({ body, lathe, tube, stars }) {
      const [x, y, r] = [340, 196, 92];
      for (const way of [-1, 1]) {
        tube([[x + way * 36, y - 82], [x + way * 66, y - 134]], 4.5, { cut: true });
        body("moon", x + way * 70, y - 140, 10, { on: "smooth" });
      }
      lathe([x + 88, y], [x + 150, y], [[0, 10], [0.7, 10], [0.75, 14], [1, 14]], { tilt: 0.2 });
      tube(ellipse(x + 168, y - 24, 20, 22, { steps: 24 }).slice(0, -1), 4.5, { closed: true, raw: true });
      tube(ellipse(x + 168, y + 24, 20, 22, { steps: 24 }).slice(0, -1), 4.5, { closed: true, raw: true });
      body("moon", x, y, r, { lids: 0.35, gaze: [0.02, -0.02] });
      stars([70, 70, 7], [140, 210, 5], [80, 290, 6], [230, 60, 4], [580, 70, 7], [650, 200, 6], [590, 290, 5], [470, 60, 4]);
    },
  },

  jigsaw: {
    size: [720, 310],
    paint({ body, inside, hatch, fill, loop, stars, shape }) {
      const [x, y, r] = [430, 160, 124];
      const side = (from, to, out) => {
        const [dx, dy] = [to[0] - from[0], to[1] - from[1]];
        const on = (t, off) => [from[0] + dx * t - dy * off * out, from[1] + dy * t + dx * off * out];
        return smooth([on(0, 0), on(0.36, 0.02), on(0.4, 0.07), on(0.33, 0.17), on(0.5, 0.27), on(0.67, 0.17), on(0.6, 0.07), on(0.64, 0.02), on(1, 0)], { apart: 3 });
      };
      const [a, b, d, e] = [[x - 14, y - 150], [x - 150, y - 150], [x - 150, y + 4], [x - 14, y + 4]];
      const piece = [a, b, d, ...side(d, e, -1), ...side(e, a, 1)];
      const disc = ellipse(x, y, r, r, { steps: 80 });
      body("moon", x, y, r, { lids: 0.35, gaze: [-0.08, 0] });
      inside(disc, () => {
        shape(piece.map(([px, py]) => [px, py]), DARK);
        const deep = piece.map(([px, py]) => [px + 6, py + 7]);
        inside(piece, () => {
          fill(deep);
          hatch(deep, 0.3, { gap: 2.8, outline: 1.2 });
        });
      });
      loop(disc, 1.4);
      const [ox, oy] = [-172, -6];
      const moved = piece.map(([px, py]) => [px + ox, py + oy]);
      const round = ellipse(x + ox, y + oy, r, r, { steps: 80 });
      inside(moved, () => {
        body("moon", x + ox, y + oy, r, { lids: 0.35, gaze: [-0.08, 0] });
        inside(round, () => loop(moved, 3));
      });
      stars([50, 50, 6], [70, 250, 5], [290, 40, 5], [250, 250, 7], [150, 280, 4], [600, 60, 7], [650, 180, 5], [590, 280, 4]);
    },
  },

  microphone: {
    size: [720, 320],
    paint({ body, lathe, tube, line, stars }) {
      body("moon", 262, 160, 118, { lids: 0.1, gaze: [0.075, 0.015] });
      const [x, top, long] = [474, 62, 124];
      lathe([x, 282], [x, 302], [[0, 46], [0.4, 56], [1, 62]], { tilt: 0.2 });
      lathe([x, 212], [x, 288], [[0, 9], [0.12, 9], [0.16, 6], [0.8, 6], [0.86, 13], [1, 20]], { tilt: 0.2 });
      tube([[x - 54, 124], [x - 52, 172], [x - 30, 206], [x, 214], [x + 30, 206], [x + 52, 172], [x + 54, 124]], 5);
      const round = (t) => 42 * (1 - Math.abs(2 * t - 1) ** 3.4) ** 0.5 + 1;
      lathe([x, top], [x, top + long], round, { tilt: 0.12, cap: "none", gap: 3, grain: (s) => (Math.abs(s - long / 2) > 9 && s % 12 < 5 ? -0.75 : 0.08) });
      for (const y of [-9, 9]) line(Array.from({ length: 25 }, (_, i) => [x + 43 * Math.cos((i / 24) * Math.PI), top + long / 2 + y + 5 * Math.sin((i / 24) * Math.PI)]), 1.6);
      for (const way of [-1, 1]) lathe([x + way * 41, 124], [x + way * 62, 124], 8, { tilt: 0.2 });
      stars([50, 50, 6], [90, 250, 5], [400, 40, 5], [390, 276, 4], [580, 60, 7], [650, 130, 5], [600, 220, 5], [676, 270, 6], [120, 110, 4]);
    },
  },

  sunrise: {
    size: [720, 310],
    paint({ body, inside, sea, stars, line }) {
      const level = 188;
      inside([[0, 0], [720, 0], [720, level + 4], [0, level + 4]], () => body("sun", 360, level, 108, { lids: 0.35, gaze: [0, 0.01] }));
      sea(level, 310, { first: 5, grow: 1.15 });
      for (const [x, y, wide] of [[120, 84, 60], [156, 96, 80], [604, 70, 70], [574, 82, 56]]) line([[x - wide / 2, y], [x + wide / 2, y]], 1.6);
      stars([50, 40, 6], [210, 36, 4], [90, 140, 4], [520, 30, 4], [676, 40, 6], [650, 140, 4]);
    },
  },

  scales: {
    size: [720, 340],
    paint({ body, lathe, tube, line, stars }) {
      const [x, lean] = [360, 0.05];
      const arm = (way) => [x + way * 186 * Math.cos(lean), 74 + way * 186 * Math.sin(lean)];
      lathe([x, 288], [x, 312], [[0, 58], [0.4, 66], [0.5, 74], [1, 80]], { tilt: 0.2 });
      lathe([x, 62], [x, 292], [[0, 7], [0.06, 7], [0.08, 13], [0.12, 13], [0.14, 6], [0.5, 8], [0.54, 15], [0.6, 15], [0.63, 9], [0.86, 12], [0.9, 22], [1, 30]], { tilt: 0.2 });
      const pan = (way, load) => {
        const [px, py] = arm(way);
        const rim = py + 142;
        for (const off of [-58, 58]) line([[px, py + 6], [px + off, rim]], 1.4);
        load(px, rim);
        lathe([px, rim], [px, rim + 24], (t) => 64 * Math.sqrt(1 - Math.min(0.94, t) ** 2), { tilt: 0.2, cap: "none" });
        line(ellipse(px, py + 2, 5), 2);
      };
      pan(-1, (px, rim) => body("sun", px, rim - 38, 40, { lids: 0.2, gaze: [0.06, 0.01] }));
      pan(1, (px, rim) => body("moon", px, rim - 44, 52, { lids: 0.2, gaze: [-0.06, 0.01] }));
      tube([arm(-1), [x - 90, 66 - 4], [x, 70], [x + 90, 72], arm(1)], (t) => 4 + 5 * Math.sin(t * Math.PI));
      body("moon", x, 46, 13, { on: "smooth" });
      stars([50, 60, 7], [60, 280, 5], [270, 40, 5], [280, 190, 5], [450, 180, 4], [460, 36, 5], [660, 50, 6], [668, 290, 5]);
    },
  },
};
