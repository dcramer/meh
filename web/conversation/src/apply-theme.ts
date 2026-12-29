import type { Look } from "./proto.ts";

export function wear(root: HTMLElement, { isDark, colours }: Look) {
  root.dataset.theme = isDark ? "dark" : "light";
  for (const [name, colour] of Object.entries(colours)) root.style.setProperty(`--${name.replaceAll("_", "-")}`, colour);
}
