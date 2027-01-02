import { el } from "../dom.ts";
import { type Folds, onOpenAround } from "../markdown-view.ts";

const FOLDED_PX = 260;
const HIDES_AT_LEAST_PX = 48;

export const foldButton = (toggle: () => void) => el("button", { class: "card-fold", hidden: true, onclick: toggle });

export function showFold(button: HTMLButtonElement, canFold: boolean, isFolded: boolean) {
  button.hidden = !canFold;
  button.textContent = isFolded ? "Show all" : "Show less";
  button.setAttribute("aria-expanded", String(!isFolded));
}

export function folded(preview: HTMLElement, { key, opened, keep }: Folds): HTMLElement[] {
  const clip = el("div", { class: "card-clip" }, preview);
  clip.style.setProperty("--folded", `${FOLDED_PX}px`);
  let isTall = true;
  const show = () => {
    const isFolded = isTall && !opened.has(key);
    clip.classList.toggle("is-folded", isFolded);
    showFold(button, isTall, isFolded);
  };
  const toggle = () => {
    if (!opened.delete(key)) opened.add(key);
    show();
  };
  const button = foldButton(() => keep(opened.has(key) ? button : clip, toggle));
  onOpenAround(clip, () => {
    if (clip.matches(".is-folded")) toggle();
  });
  clip.addEventListener("focusin", () => {
    if (clip.matches(".is-folded:has(:focus-visible)")) toggle();
  });
  clip.addEventListener("click", ({ target }) => {
    if (!isTall && (target as Element).closest("button")) opened.add(key);
  }, true);
  new ResizeObserver(([entry]) => {
    isTall = entry!.borderBoxSize[0]!.blockSize > FOLDED_PX + HIDES_AT_LEAST_PX;
    show();
  }).observe(preview);
  show();
  return [clip, button];
}
