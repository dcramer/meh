import { ellipse } from "./tools.js";

const TURN = 2 * Math.PI;
const FINE = { fine: 2.2, step: 2.5 };

const round = (x, y, wide, tall, r) => [
  ...ellipse(x + wide - r, y + r, r, r, { from: 0.75, to: 1, steps: 6 }), ...ellipse(x + wide - r, y + tall - r, r, r, { from: 0, to: 0.25, steps: 6 }),
  ...ellipse(x + r, y + tall - r, r, r, { from: 0.25, to: 0.5, steps: 6 }), ...ellipse(x + r, y + r, r, r, { from: 0.5, to: 0.75, steps: 6 }),
];

export const emblems = {
  sun: ({ body }) => body("sun", 32, 32, 20, { lids: 0.1, ...FINE }),
  moon: ({ body }) => body("moon", 32, 32, 30, { lids: 0.1, ...FINE }),
  planet({ arc, body }) {
    arc(32, 32, 31, 8, Math.PI, TURN, 1.4);
    body("moon", 32, 32, 20, { on: "banded", ...FINE });
    arc(32, 32, 31, 8, 0, Math.PI, 1.4);
  },
  star: ({ star }) => star(32, 32, 28),
  craft({ line, loop, fill }) {
    for (const [from, to] of [[2, 22], [42, 62]]) {
      const panel = [[from, 24], [to, 24], [to, 42], [from, 42]];
      fill(panel);
      loop(panel, 1.6);
      for (let x = from + 5; x < to - 1; x += 5) line([[x, 24], [x, 42]], 1);
      line([[from, 33], [to, 33]], 1);
      for (let x = from + 1; x < to; x += 2) line([[x, 34], [x, 41]], 0.6);
    }
    line([[22, 33], [42, 33]], 2);
    const hull = round(25, 19, 14, 28, 3);
    fill(hull);
    loop(hull, 1.7);
    for (let y = 22; y < 45; y += 2.2) line([[33.5 - (y % 4) / 3, y], [37.6, y]], 1.1);
    line([[32, 19], [32, 13]], 1.6);
    line(ellipse(32, 5, 9, 8, { from: 0.03, to: 0.47, steps: 14 }), 1.7);
    line([[23, 6], [41, 6]], 1.3);
    line([[32, 6], [32, 1.5]], 1.3);
  },
  far({ line, star }) {
    for (const turn of [0, 0.5]) {
      for (let arm = 0; arm < 5; arm++) {
        const points = Array.from({ length: 34 }, (_, i) => {
          const t = i / 33;
          const angle = (turn + t * 0.72 + arm * 0.022) * TURN;
          const r = 5 + t * (25 - arm * 1.1);
          const [x, y] = [Math.cos(angle) * r, Math.sin(angle) * r * 0.5];
          return [32 + x * 0.94 + y * 0.34, 32 - x * 0.34 + y * 0.94];
        });
        line(points.slice(arm * 2), 1.7 - arm * 0.25);
      }
    }
    star(32, 32, 9);
    for (const [x, y, size] of [[10, 14, 3], [55, 50, 3.5], [50, 8, 2.5]]) star(x, y, size);
  },
  window({ line, loop, fill, body }) {
    const edge = round(4, 10, 56, 44, 5);
    const side = edge.map(([x, y]) => [x + 2.4, y + 2.6]);
    fill(side, "var(--on-band)");
    fill(edge);
    loop(edge, 1.7);
    line([[4, 19], [60, 19]], 1.4);
    for (const x of [9, 13.5, 18]) loop(ellipse(x, 14.6, 1.2, 1.2, { steps: 8 }), 1.1);
    body("moon", 32, 36.5, 13, { lids: 0.1, ...FINE });
  },
  phone({ line, loop, fill, body }) {
    const edge = round(17, 2, 30, 60, 6);
    fill(edge.map(([x, y]) => [x + 2.6, y + 1.6]), "var(--on-band)");
    fill(edge);
    loop(edge, 1.7);
    loop(round(20, 5, 24, 54, 4), 1);
    line([[29, 9], [35, 9]], 2);
    body("moon", 32, 35, 10, { lids: 0.1, ...FINE });
  },
  log({ line, loop, fill }) {
    const sheet = [[14, 8], [50, 8], [50, 52], [14, 52]];
    fill(sheet);
    line([[14, 10], [14, 53]], 1.6);
    line([[50, 10], [50, 53]], 1.6);
    for (let y = 17; y < 48; y += 5) line([[19, y], [19 + 26 * (0.55 + 0.45 * Math.abs(Math.sin(y * 2.3))), y]], 1.5);
    for (const y of [8, 54]) {
      const roll = round(8, y - 4, 48, 8, 4);
      fill(roll);
      loop(roll, 1.6);
      for (let x = 13; x < 53; x += 2) line([[x, y + 0.5], [x, y + 3.2]], 0.8);
    }
  },
};
