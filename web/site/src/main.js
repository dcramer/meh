import { offer } from "./download.js";
import { draw } from "./face.js";

const NARROW = 820; // Also in style.css.

const FACES = {
  night: {
    kind: "moon",
    place: (w, h) => (w > NARROW ? [w * 0.765, h * 0.5, Math.min(h * 0.475, w * 0.31)] : [w * 0.56, Math.min(w * 0.52, 310), Math.min(w * 0.43, 260)]),
    // Across and down, as parts of the width and height, then a size.
    stars: (w) =>
      w > NARROW
        ? [[0.31, 0.12, 11], [0.44, 0.24, 6], [0.2, 0.2, 5], [0.415, 0.065, 5], [0.43, 0.84, 9], [0.36, 0.93, 5], [0.12, 0.9, 6], [0.965, 0.07, 8]]
        : [[0.06, 0.26, 6], [0.95, 0.11, 9], [0.05, 0.72, 8], [0.93, 0.8, 5]],
  },
  day: {
    kind: "sun",
    place: (w, h) => (w > NARROW ? [w * 0.79, h * 0.5, Math.min(h * 0.375, w * 0.225)] : [w * 0.56, Math.min(w * 0.52, 310), Math.min(w * 0.31, 180)]),
  },
};

const canvas = document.querySelector("canvas");
let time;
let face;

function show() {
  const now = tellTime(); // In index.astro, so it can run before the first paint.
  if (now === time) return;
  time = now;
  face?.stop();
  const style = getComputedStyle(document.documentElement);
  face = draw(canvas, { ...FACES[time], ground: style.getPropertyValue("--ink"), ink: style.getPropertyValue("--text") });
}

show();
setInterval(show, 60_000);
document.addEventListener("visibilitychange", show);
document.addEventListener("pointermove", (event) => face.follow(event));
offer(document.querySelector(".get"));
