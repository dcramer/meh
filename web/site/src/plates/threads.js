import { ellipse, smooth } from "./tools.js";

export const threads = {
  broom: {
    size: [720, 330],
    paint({ body, stars, tube, lathe, line, fill }) {
      const floor = 282;
      line([[70, floor], [650, floor]], 1.5);
      body("moon", 196, floor - 47, 47, { lids: 0.3, gaze: [0.06, 0.01] });
      const [top, low] = [[[398, 168], [434, 192]], [[268, floor - 4], [392, floor + 2]]];
      const bristle = (across, down) => {
        const [from, to] = [0, 1].map((side) => [top, low].map((end) => end[0][side] + (end[1][side] - end[0][side]) * across));
        const bend = Math.sin(down * Math.PI) * 13;
        return [from[0] + (from[1] - from[0]) * down + bend, to[0] + (to[1] - to[0]) * down + bend * 0.4];
      };
      const strand = (across, short = 0) => Array.from({ length: 13 }, (_, i) => bristle(across, (i / 12) * (1 - short)));
      fill([...strand(0), ...strand(1).reverse()]);
      for (let i = 0; i <= 38; i++) line(strand(i / 38, ((i * 7) % 5) * 0.012), i % 38 === 0 ? 1.8 : 0.9 + (i / 38) * 1.1);
      for (const down of [0.2, 0.32]) line(Array.from({ length: 9 }, (_, i) => bristle(i / 8, down)), 3);
      tube([[428, 164], [548, 6]], 6.5, { cut: true });
      lathe([436, 154], [409, 190], [[0, 11], [0.45, 20], [1, 24]], { tilt: 0.15 });
      stars([118, 268, 11], [140, 246, 7], [92, 274, 6], [256, 268, 9], [246, 244, 5], [128, 222, 4], [160, 180, 5]);
      stars([90, 80, 7], [220, 60, 5], [330, 110, 4], [610, 90, 8], [660, 190, 5], [560, 200, 4], [300, 40, 4], [500, 250, 5]);
    },
  },

  spool: {
    size: [720, 300],
    paint({ body, lathe, tube, stars, star }) {
      lathe([190, 232], [190, 250], 74, { tilt: 0.24 });
      const wound = (t) => 50 + 9 * Math.sin(Math.PI * t) ** 0.6;
      lathe([190, 84], [190, 238], wound, { tilt: 0.24, gap: 4.2, cap: "none" });
      lathe([190, 62], [190, 80], 74, { tilt: 0.24 });
      lathe([190, 61], [190, 63], 15, { tilt: 0.24, cap: "open", outline: 1.2 });
      tube([[247, 196], [292, 236], [352, 226], [372, 170], [330, 138], [300, 176], [340, 232], [424, 212], [474, 130], [532, 52], [570, 34], [580, 50], [580, 98]], 2, { outline: 1.1 });
      star(574, 35, 12);
      body("moon", 580, 176, 78, { lids: 0.25, gaze: [-0.05, 0.02] });
      stars([62, 60, 6], [80, 210, 5], [330, 60, 6], [420, 90, 4], [440, 262, 5], [668, 70, 7], [690, 236, 5], [286, 40, 4]);
    },
  },

  scroll: {
    size: [720, 300],
    paint({ body, paper, line, stars, pencil }) {
      const wave = (x) => 118 - 8 * Math.sin(((x - 300) / 340) * 2 * Math.PI);
      const strip = (from, to, tall, drop = 0) => {
        const xs = Array.from({ length: 41 }, (_, i) => from + ((to - from) * i) / 40);
        return [...xs.map((x) => [x, wave(x) + drop]), ...xs.toReversed().map((x) => [x, wave(x) + drop + tall])];
      };
      const tail = strip(586, 690, 58, 34);
      tail.splice(41, 0, [664, wave(690) + 63]);
      paper(tail, (x) => 0.62 - (x - 586) / 170);
      paper([[586, wave(586) + 92], [640, wave(640) + 62], [640, wave(640) + 34], [586, wave(586) + 34]], 0.85, { gap: 2.6 });
      paper([[250, 200], [262, 176], [300, wave(300)], [300, wave(300) + 62]], (x) => 0.75 - (x - 250) / 90, { lean: -0.9 });
      paper(strip(300, 640, 62), (x) => 0.7 * Math.max(0, 1 - Math.min(x - 300, 640 - x) / 26) ** 1.5);
      for (const drop of [5, 57]) line(strip(300, 640, 0, drop).slice(0, 41), 0.7, pencil);
      body("moon", 160, 158, 100, { lids: 0.5, gaze: [0.07, -0.01] });
      stars([40, 50, 6], [300, 48, 6], [420, 40, 4], [330, 244, 5], [450, 232, 8], [560, 262, 5], [680, 60, 6], [46, 270, 4]);
    },
  },

  tree: {
    size: [720, 340],
    paint({ body, tube, stars, swell, fill }) {
      const thin = (from, to) => (t) => from + (to - from) * t ** 0.8;
      const limb = (points, from, to) => tube(points, thin(from, to), { gap: 2.9 });
      limb([[266, 184], [236, 214], [232, 232]], 5, 2.4);
      limb([[466, 170], [500, 206], [506, 224]], 5, 2.4);
      limb([[362, 214], [300, 186], [226, 180], [168, 140]], 11, 3);
      limb([[366, 196], [430, 170], [500, 172], [560, 128]], 11, 3);
      limb([[358, 170], [330, 116], [292, 92], [282, 72]], 8, 2.6);
      limb([[368, 176], [396, 120], [440, 96], [448, 70]], 8, 2.6);
      for (const [from, to] of [[340, 262], [350, 314], [368, 412], [366, 470]]) limb([[from, 300], [(from + to) / 2, 316], [to, 329]], 9, 2);
      limb([[350, 322], [355, 290], [364, 240], [361, 190], [366, 140], [366, 96]], 25, 4);
      fill([[300, 329], [440, 329], [440, 352], [300, 352]]);
      const fruit = [[150, 122, 38], [236, 258, 30], [268, 48, 30], [366, 66, 36], [464, 46, 30], [582, 110, 38], [510, 252, 30]];
      fruit.forEach(([x, y, r], i) => body("moon", x, y, r, { lids: [0.3, -1.5, 0.4, 0.2, -1.5, 0.35, 0.1][i], gaze: [x < 360 ? 0.05 : -0.05, 0.02] }));
      for (let i = 0; i < 5; i++) {
        const wide = 300 - i * 46;
        swell(Array.from({ length: 60 }, (_, j) => {
          const x = 360 - wide + (j / 59) * 2 * wide;
          return [x, 330 - 4 * Math.cos((x - 360) / 190) + i * 3.4, 0, Math.abs(Math.sin(x / 31 + i * 1.9)) * 1.1];
        }));
      }
      stars([60, 60, 6], [86, 220, 5], [190, 56, 4], [356, 18, 4], [540, 40, 5], [660, 60, 7], [650, 214, 5]);
    },
  },

  pulley: {
    size: [720, 330],
    paint({ body, lathe, tube, hatch, line, stars, loop, fill }) {
      const [x, y, r] = [360, 92, 58];
      lathe([210, 16], [510, 16], 8, { tilt: 0.12 });
      hatch([[x - 13, 10], [x + 13, 10], [x + 9, y + 8], [x - 9, y + 8]], 0.75, { lean: 1.57 });
      const wheel = Array.from({ length: 16 }, (_, i) => [x + Math.cos((i / 16) * 2 * Math.PI) * r, y + Math.sin((i / 16) * 2 * Math.PI) * r]);
      for (let i = 0; i < 6; i++) {
        const angle = (i / 6) * 2 * Math.PI + 0.3;
        tube([[x, y], [x + Math.cos(angle) * r, y + Math.sin(angle) * r]], 4, { cut: true, outline: 1.1 });
      }
      tube(wheel, 7, { closed: true });
      const arc = ellipse(x, y, r + 9, r + 9, { from: 0.5, to: 1, steps: 24 });
      tube([[x - r - 9, 178], [x - r - 9, 130], ...arc, [x + r + 9, 130], [x + r + 9, 238]], 4.2, { twist: 3, raw: false });
      hatch([[x - 7, 24], [x + 7, 24], [x + 6, y], [x - 6, y]], 0.8, { lean: 1.57 });
      const hub = ellipse(x, y, 11);
      fill(hub);
      hatch(hub, 0.6);
      loop(ellipse(x, y, 4), 1.2);
      body("moon", x - r - 9, 238, 72, { lids: 0.35, gaze: [0.05, -0.03] });
      const hook = x - r - 9;
      loop(ellipse(hook, 165, 7, 8), 3);
      lathe([x + r + 9, 232], [x + r + 9, 272], [[0, 7], [0.2, 10], [0.55, 8], [0.85, 12], [1, 8]], { tilt: 0.2 });
      stars([80, 70, 7], [140, 220, 5], [180, 110, 4], [560, 90, 6], [620, 210, 8], [530, 280, 4], [660, 50, 4], [60, 290, 5]);
    },
  },

  book: {
    size: [720, 330],
    paint({ body, paper, line, arc, stars, pencil }) {
      const page = (way) => {
        const at = (u, v) => [360 + way * u * (206 + 22 * v), 172 + 96 * v - 30 * Math.sin(Math.PI * u ** 0.62) * (1 - 0.1 * v) + 10 * u];
        const row = (v, from = 0, to = 1) => Array.from({ length: 31 }, (_, i) => at(from + ((to - from) * i) / 30, v));
        const edge = [...row(0), ...row(1).reverse()];
        for (let i = 5; i > 0; i--) {
          const under = edge.map(([x, y]) => [x + way * i * 1.6, y + i * 3.6]);
          paper(under, 0, { outline: 1.1 });
        }
        paper(edge, (x) => {
          const u = Math.abs(x - 360) / 217;
          return way < 0 ? 0.36 - 0.9 * u : 0.6 - 1.7 * u;
        });
        for (let i = 0; i < 8; i++) {
          const v = 0.16 + i * 0.095;
          const [from, to] = [0.17 + [0, 0.07, 0.07, 0.14, 0.07, 0, 0, 0.07][i], 0.17 + [0.4, 0.68, 0.5, 0.62, 0.3, 0.06, 0.55, 0.45][(i + (way > 0 ? 3 : 0)) % 8]];
          line(row(v, Math.min(from, to), Math.max(from, to) + 0.1), 2.2, pencil);
        }
      };
      page(-1);
      page(1);
      const planets = [[190, 78, 36, "banded"], [360, 70, 44, "smooth"], [530, 78, 36, "pitted"]];
      for (const [x, y, r, surface] of planets) {
        arc(x, y, r * 1.6, r * 0.42, Math.PI, 2 * Math.PI, 1);
        body("moon", x, y, r, { on: surface });
        arc(x, y, r * 1.6, r * 0.42, 0, Math.PI, 1);
      }
      stars([60, 60, 6], [280, 32, 4], [448, 30, 5], [92, 190, 5], [640, 50, 6], [650, 190, 4], [276, 116, 4], [444, 118, 4]);
    },
  },
};
