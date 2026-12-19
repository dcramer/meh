type Props = {
  class?: string;
  title?: string;
  label?: string;
  key?: string;
  hidden?: boolean;
  onclick?: (event: MouseEvent) => void;
};

type Child = Node | string | null | false | undefined;

export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Props = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (props.class) node.className = props.class;
  if (props.title) node.title = props.title;
  if (props.label) node.setAttribute("aria-label", props.label);
  if (props.key) node.dataset.key = props.key;
  if (props.hidden) node.hidden = true;
  if (props.onclick) node.addEventListener("click", props.onclick as EventListener);
  if (node instanceof HTMLButtonElement) node.type = "button";
  node.append(...children.filter((child): child is Node | string => !!child));
  return node;
}

const takers = new WeakMap<Element, (next: Element) => void>();

export function grows<E extends Element>(node: E, take: (next: E) => void): E {
  takers.set(node, take as (next: Element) => void);
  return node;
}

export function patch(parent: Node, next: (Node | string)[]) {
  next.forEach((child, i) => {
    const node = typeof child === "string" ? document.createTextNode(child) : child;
    const old = parent.childNodes[i];
    if (!old) parent.appendChild(node);
    else if (!patchInto(old, node)) parent.replaceChild(node, old);
  });
  while (parent.childNodes.length > next.length) parent.lastChild!.remove();
}

export function patchInto(old: Node, next: Node): boolean {
  if (old instanceof Text && next instanceof Text) {
    if (next.data.startsWith(old.data)) {
      if (next.length > old.length) old.appendData(next.data.slice(old.length));
    } else old.data = next.data;
    return true;
  }
  if (!(old instanceof Element && next instanceof Element) || !sameTag(old, next)) return false;
  const take = takers.get(old);
  if (take) take(next);
  else patch(old, [...next.childNodes]);
  return true;
}

function sameTag(old: Element, next: Element): boolean {
  if (old.tagName !== next.tagName || takers.has(old) !== takers.has(next)) return false;
  const names = next.getAttributeNames();
  return names.length === old.getAttributeNames().length && names.every((name) => old.getAttribute(name) === next.getAttribute(name));
}

export type IconName = keyof typeof ICONS;

const ICONS = {
  steps: ["M4 7h16M4 12h10M4 17h13", 2],
  run: ["M5 7l5 5-5 5M12 17h7", 2],
  done: ["M5 12l5 5 9-10", 2.4],
  failed: ["M6 6l12 12M18 6L6 18", 2.6],
  paused: ["M8.4 6v12M15.6 6v12", 3.6],
  told: ["M4 12h14M12.5 6.5L18 12l-5.5 5.5", 2],
  heard: ["M20 12H6M11.5 6.5L6 12l5.5 5.5", 2],
  stopped: ["M7 7h10v10H7z", 2],
  pull: ["M7 8.5v7M7 8.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM7 20.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM17 15.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM17 15.5V9a3 3 0 0 0-3-3h-2", 2],
  merged: ["M7 8.5v12M7 8.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM17 18.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM7 8.5a7.5 7.5 0 0 0 7.5 7.5", 2],
  draft: ["M7 8.5v7M7 8.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM7 20.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM17 20.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM17 11v.01M17 6v.01", 2],
  closed: ["M7 8.5v7M7 8.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM7 20.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM17 20.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM17 15.5v-4M14.5 3.5l5 5M19.5 3.5l-5 5", 2],
  model: ["M4 8h13M14 5l3 3-3 3M20 16H7M10 13l-3 3 3 3", 2],
  note: ["M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 11.5v4.5M12 8v.01", 2],
  down: ["M12 5v13M6 12.5l6 6 6-6", 2.2],
  wait: ["M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 7.5V12l3 2", 2],
  opens: ["M9.5 6.5l5.5 5.5-5.5 5.5", 2.2],
  left: ["M14.5 6L8.5 12l6 6", 2.2],
  right: ["M9.5 6l6 6-6 6", 2.2],
  edit: ["M21.2 6.8a2.8 2.8 0 0 0-4-4L3.8 16.2a2 2 0 0 0-.5.8L2 21.4a.5.5 0 0 0 .6.6L7 20.7a2 2 0 0 0 .8-.5zM15 5l4 4", 2],
  remove: ["M18 6L6 18M6 6l12 12", 2],
  smaller: ["M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16zM21 21l-4.3-4.3M8 11h6", 2],
  larger: ["M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16zM21 21l-4.3-4.3M8 11h6M11 8v6", 2],
  save: ["M12 4v11M7 10.5l5 5 5-5M4 20h16", 2],
  send: ["M5 12l7-7 7 7M12 19V5", 2],
  grip: ["M9 5v.01M9 12v.01M9 19v.01M15 5v.01M15 12v.01M15 19v.01", 3],
  panel: ["M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM15 3v18", 2],
  outside: ["M15 3h6v6M10 14L21 3M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6", 2],
  copy: ["M10 8h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H10a2 2 0 0 1-2-2V10a2 2 0 0 1 2-2zM4 16a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2", 2],
} as const;

const OUTLINES = {
  running: "Running",
  background: "In the background",
  doing: "Doing now",
  pending: "Not started",
  later: "Goes on later",
} as const;

type MarkName = IconName | keyof typeof OUTLINES;

const LABELS: Partial<Record<MarkName, string>> = { ...OUTLINES, failed: "Failed", paused: "Paused" };

const SIDEBAR_CIRCLE = { across: 11, radius: 10.4, stroke: 3.2 };
const ICON_ACROSS = 14;
const asInSidebar = (length: number) => ((length * SIDEBAR_CIRCLE.across) / ICON_ACROSS).toFixed(2);
const isOutline = (name: MarkName): name is keyof typeof OUTLINES => name in OUTLINES;

export function setIcon(box: Element, name: MarkName | null) {
  if (box.firstElementChild?.classList.contains(`is-${name}`)) return;
  box.replaceChildren(...(name ? [icon(name)] : []));
}

export function icon(name: MarkName): SVGSVGElement {
  const svg = make("svg", { width: String(ICON_ACROSS), height: String(ICON_ACROSS), viewBox: "0 0 24 24", class: `icon is-${name}` });
  const label = LABELS[name];
  if (label) {
    svg.setAttribute("role", "img");
    svg.setAttribute("aria-label", label);
  } else {
    svg.setAttribute("aria-hidden", "true");
  }
  if (isOutline(name)) {
    svg.append(make("circle", { cx: "12", cy: "12", r: asInSidebar(SIDEBAR_CIRCLE.radius), "stroke-width": asInSidebar(SIDEBAR_CIRCLE.stroke), pathLength: "1" }));
  } else {
    const [d, width] = ICONS[name];
    svg.append(make("path", { d, "stroke-width": String(width), pathLength: "1" }));
  }
  return svg;
}

export function ring() {
  const circle = (is: string) => make("circle", { cx: "12", cy: "12", r: "8", "stroke-width": "3", pathLength: "1", class: is });
  const soFar = circle("so-far");
  const svg = make("svg", { width: "14", height: "14", viewBox: "0 0 24 24", class: "icon ring", "aria-hidden": "true" });
  svg.append(circle("whole"), soFar);
  return { el: svg, fill: (share: number) => soFar.style.setProperty("stroke-dashoffset", String(1 - share)) };
}

export function iconButton(name: IconName, label: string, act: () => void): HTMLButtonElement {
  const onclick = ({ detail }: MouseEvent) => {
    const isTheRestOfADoubleClick = detail > 1;
    if (!isTheRestOfADoubleClick) act();
  };
  return el("button", { class: "icon-button", title: label, label, onclick }, icon(name));
}

export function name(button: HTMLButtonElement, label: string) {
  if (button.title === label) return;
  button.title = label;
  button.setAttribute("aria-label", label);
}

export function make<K extends keyof SVGElementTagNameMap>(tag: K, attributes: Record<string, string>) {
  const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, value);
  return node;
}

export function inUse(node: Element): boolean {
  if (node.contains(document.activeElement)) return true;
  const selection = getSelection();
  return !!selection && !selection.isCollapsed && selection.containsNode(node, true);
}
