// How things move here. The lengths, distances and curve are in style.css, and are the
// app's own (crates/meh-app/src/motion.rs). When to use which is in docs/motion.md.
//
// A class says what happened and the styles do the rest. It can stay on, because an
// animation plays once. Nothing here changes a size or a place in the page: the reader's
// place depends on those. With less motion the styles turn all of it off.

/** The most that wait for each other. */
const IN_TURN = 6;

/** It turned up: it fades in and rises into place, a moment after the `turn`s before it. */
export function arrive(node: HTMLElement, turn = 0) {
  node.style.setProperty("--turn", String(Math.min(turn, IN_TURN)));
  node.classList.add("arrives");
}

/** It was drawn again while it was still arriving. The new one, already in the page, goes on from there. */
export function carryOn(at: number | null, node: HTMLElement) {
  if (at === null) return;
  arrive(node);
  for (const animation of node.getAnimations()) animation.currentTime = at;
}

/** How far along something is in arriving, or null if it's there. */
export function arriving(node: HTMLElement): number | null {
  if (!node.classList.contains("arrives")) return null;
  const going = node.getAnimations().find((animation) => animation.playState === "running");
  return going ? Number(going.currentTime) : null;
}

/** You opened it. */
export function open(node: HTMLElement) {
  node.classList.add("opens");
}

const system = matchMedia("(prefers-reduced-motion: reduce)");

/** What the system asks for, now and whenever it changes. */
export function onSystemMotion(tell: (less: boolean) => void) {
  tell(system.matches);
  system.addEventListener("change", () => tell(system.matches));
}
