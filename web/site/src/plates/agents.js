import { ball, banded, plain } from "../face.js";
import { ellipse, smooth } from "./tools.js";

const struck = (u, v, open) => plain(u, v, open) - 0.8 * ball(u, v);
struck.hasFace = true;

export const agents = {
  three: {
    size: [720, 292],
    paint({ body, stars }) {
      body("moon", 150, 138, 84, { lids: 0.15, gaze: [0.07, 0.01] });
      body("moon", 570, 138, 84, { lids: 0.9, gaze: [-0.07, 0], surface: banded });
      body("moon", 360, 146, 98, { lids: -0.15, gaze: [0, 0.03], surface: plain });
      stars([40, 40, 6], [254, 34, 5], [466, 30, 6], [686, 48, 5], [252, 238, 5], [470, 244, 4], [36, 232, 4], [690, 226, 6]);
    },
  },

  coins: {
    size: [720, 290],
    paint({ body, line, hatch, stars, fill, loop, paper, pencil }) {
      body("moon", 190, 150, 104, { lids: 0.3, gaze: [0.075, 0.03] });
      const pile = [[410, 5], [500, 8]];
      const coin = (x, y) => {
        const flat = ellipse(x, y, 50, 17);
        const rim = [...ellipse(x, y + 13, 50, 17, { from: 0, to: 0.5 }), ...ellipse(x, y, 50, 17, { from: 0.5, to: 1 })];
        paper(rim, 0);
        paper(flat, 0.22);
        for (let i = 1; i < 34; i++) {
          const angle = (i / 34) * Math.PI;
          const [cx, cy] = [x + Math.cos(angle) * 50, y + Math.sin(angle) * 17];
          line([[cx, cy + 1], [cx, cy + 12]], i > 16 ? 0.8 : 1.7, pencil);
        }
      };
      for (const [x, count] of pile) for (let i = 0; i < count; i++) coin(x + [0, 3, -2, 4, -3, 1, -1, 2][i], 240 - i * 14);
      for (const [x, count] of pile) {
        const y = 240 - (count - 1) * 14;
        const top = x + [0, 3, -2, 4, -3, 1, -1, 2][count - 1];
        loop(ellipse(top, y, 40, 13.6), 0.9, pencil);
      }
      const [x, y] = [622, 192];
      const thick = ellipse(x + 9, y + 2, 66);
      fill(thick);
      hatch(thick, 0.1, { gap: 2.6 });
      body("moon", x, y, 66, { surface: struck, lids: -0.1, gaze: [-0.03, 0.02] });
      loop(ellipse(x, y, 61), 0.8);
      stars([50, 40, 6], [330, 50, 7], [420, 90, 5], [600, 60, 6], [690, 80, 4], [330, 250, 4]);
    },
  },

  plug: {
    size: [720, 270],
    paint({ body, lathe, tube, hatch, stars }) {
      tube([[196, 170], [250, 214], [306, 190], [296, 130], [256, 140], [270, 196], [330, 214], [370, 160], [404, 136], [430, 136]], 4.5, { gap: 2.4 });
      body("moon", 126, 132, 92, { lids: 0.4, gaze: [0.07, 0.01] });
      for (const y of [122, 150]) lathe([514, y], [476, y], 3.6, { tilt: 0.2, gap: 2.6, outline: 1.2 });
      lathe([482, 136], [430, 136], [[0, 27], [0.25, 28], [0.3, 24], [0.7, 20], [1, 8]], { tilt: 0.26 });
      body("moon", 622, 136, 78, { on: "smooth" });
      for (const y of [120, 150]) hatch(ellipse(566, y, 5, 7.5), 0, { gap: 2 });
      stars([30, 30, 5], [250, 50, 7], [372, 66, 5], [460, 40, 5], [540, 236, 6], [420, 238, 4], [690, 30, 5], [36, 244, 5]);
    },
  },

  reading: {
    size: [720, 300],
    paint({ body, line, stars, fill, loop, paper, pencil }) {
      body("moon", 132, 122, 78, { lids: 0.05, gaze: [0.06, 0.05] });
      body("moon", 588, 122, 78, { lids: 0.35, gaze: [-0.06, 0.05], surface: banded });
      body("moon", 360, 104, 86, { lids: -0.1, gaze: [0, 0.06], surface: plain });
      const curl = (way, y, reach) => smooth([[360, y], [360 + way * 60, y - 17], [360 + way * 130, y - 14], [360 + way * reach, y + 4]]);
      const page = (way, down) => [...curl(way, 184 + down, 188), ...curl(way, 272 + down, 206).reverse()];
      const cover = [[166, 192], [554, 192], [576, 288], [144, 288]];
      fill(cover);
      loop(cover, 1.6);
      for (const down of [9, 6, 3, 0]) for (const way of [-1, 1]) paper(page(way, down), (x) => 0.55 * Math.max(0, 1 - Math.abs(x - 360) / 46), { lean: 1.5, gap: 2.8 });
      for (const way of [-1, 1]) {
        for (let row = 0; row < 5; row++) {
          const y = 203 + row * 14;
          const words = curl(way, y, 192 + row * 3).filter(([x]) => Math.abs(x - 360) > 34 && Math.abs(x - 360) < (row === 4 ? 104 : 164));
          line(words, row === 0 ? 4.4 : 1.8, pencil);
        }
      }
      stars([36, 34, 6], [238, 28, 5], [482, 32, 6], [690, 40, 5], [44, 236, 5], [676, 232, 6], [100, 262, 4], [628, 270, 4]);
    },
  },
};
