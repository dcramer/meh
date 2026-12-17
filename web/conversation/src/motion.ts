export function arrive(node: HTMLElement) {
  node.classList.add("arrives");
}

export function open(node: HTMLElement) {
  node.classList.add("opens");
}

export function slide(nodes: Iterable<HTMLElement>, change: () => void) {
  const all = [...nodes];
  const top = (node: HTMLElement) => node.getBoundingClientRect().top;
  const before = all.map(top);
  for (const node of all) node.classList.remove("slides");
  change();
  for (const node of all) node.style.translate = "";
  const by = all.map((node, i) => (node.isConnected ? before[i]! - top(node) : 0));
  const moved = all.filter((node, i) => {
    if (Math.abs(by[i]!) < 1) return false;
    node.style.translate = `0 ${by[i]}px`;
    return true;
  });
  if (!moved.length) return;
  void document.body.offsetHeight;
  for (const node of moved) {
    node.classList.add("slides");
    node.style.translate = "";
  }
}

const system = matchMedia("(prefers-reduced-motion: reduce)");

export function onSystemMotion(tell: (less: boolean) => void) {
  tell(system.matches);
  system.addEventListener("change", () => tell(system.matches));
}
