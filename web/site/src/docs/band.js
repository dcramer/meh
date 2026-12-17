import { draw } from "../face.js";

const UP_TO_THE_NOSE = 0.32;
const AIR = 8;

const LOOKS = {
  light: { kind: "sun", reach: 1.5, small: 102, big: 0.43, bigAt: 0.84, narrow: 92 },
  dark: { kind: "moon", reach: 1.02, small: 132, big: 0.52, bigAt: 0.77, narrow: 116 },
};
const STARS = [[0.05, 0.62, 6], [0.13, 0.42, 4], [0.56, 0.36, 4], [0.64, 0.5, 7], [0.7, 0.78, 5], [0.975, 0.4, 7]];
const NARROW_STARS = [[0.08, 0.72, 6], [0.2, 0.88, 4], [0.9, 0.66, 7], [0.82, 0.9, 5]];

const canvas = document.querySelector("canvas.face");
const contents = document.querySelector(".right-sidebar-container");
const isBig = canvas?.dataset.size === "big";
const column = () => contents.getBoundingClientRect();
const isNarrow = () => getComputedStyle(contents).display === "contents";

function place({ reach, small, big, bigAt, narrow }) {
  return (w, h) => {
    if (isNarrow()) return [w / 2, h - narrow * UP_TO_THE_NOSE, narrow];
    const { left, width } = column();
    const r = isBig ? Math.min(h * big, width * 0.46 * (reach > 1.2 ? 1 : 1.2)) : Math.min(small, width / 2 / reach + AIR * 2);
    const x = Math.min(left + width / 2, w - r * reach - AIR);
    return [x, isBig ? h * bigAt : h - r * UP_TO_THE_NOSE, r];
  };
}

let face;
function show() {
  face?.stop();
  const root = document.documentElement;
  const style = getComputedStyle(root);
  const look = LOOKS[root.dataset.theme];
  face = draw(canvas, {
    kind: look.kind,
    ground: style.getPropertyValue("--band"),
    ink: style.getPropertyValue("--on-band"),
    place: place(look),
    stars: look.kind === "moon" ? () => (isNarrow() ? NARROW_STARS : STARS) : undefined,
  });
}

if (canvas && contents) {
  show();
  new MutationObserver(show).observe(document.documentElement, { attributeFilter: ["data-theme"] });
  document.addEventListener("pointermove", (event) => face.follow(event));
}
