export function arrive(node: HTMLElement) {
  node.classList.add("arrives");
}

export function open(node: HTMLElement) {
  node.classList.add("opens");
}

const system = matchMedia("(prefers-reduced-motion: reduce)");

export function onSystemMotion(tell: (less: boolean) => void) {
  tell(system.matches);
  system.addEventListener("change", () => tell(system.matches));
}
