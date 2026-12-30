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
  artifact: ["M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z", 1.8],
  stopped: ["M7 7h10v10H7z", 2],
  "git-pull-request": ["M9 6a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM6 9v12M21 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM13 6h3a2 2 0 0 1 2 2v7", 2],
  "git-merge": ["M9 6a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM6 21V9a9 9 0 0 0 9 9M21 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0z", 2],
  "git-pull-request-draft": ["M9 6a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM6 9v12M21 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM18 6V5M18 11v-1", 2],
  "git-pull-request-closed": ["M9 6a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM6 9v12M21 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM15.5 3.5l5 5M15.5 8.5l5-5M18 11.62V15", 2],
  "git-merge-conflict": ["M12 6h4a2 2 0 0 1 2 2v7M6 12v9M8.5 3.5l-5 5M8.5 8.5l-5-5M21 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0z", 2],
  "git-pull-request-arrow": ["M8 6a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM5 9v12M22 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM15 9l-3-3 3-3M12 6h5a2 2 0 0 1 2 2v7", 2],
  model: ["M4 8h13M14 5l3 3-3 3M20 16H7M10 13l-3 3 3 3", 2],
  note: ["M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 11.5v4.5M12 8v.01", 2],
  down: ["M12 5v13M6 12.5l6 6 6-6", 2.2],
  unplug: ["M19 5l3-3M2 22l3-3M6.3 20.3a2.4 2.4 0 0 0 3.4 0L12 18l-6-6-2.3 2.3a2.4 2.4 0 0 0 0 3.4zM7.5 13.5L10 11M10.5 16.5L13 14M12 6l6 6 2.3-2.3a2.4 2.4 0 0 0 0-3.4l-2.6-2.6a2.4 2.4 0 0 0-3.4 0z", 2],
  wait: ["M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 7.5V12l3 2", 2],
  goal: ["M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0zM18 12a6 6 0 1 1-12 0 6 6 0 0 1 12 0zM14 12a2 2 0 1 1-4 0 2 2 0 0 1 4 0z", 2],
  opens: ["M9.5 6.5l5.5 5.5-5.5 5.5", 2.2],
  left: ["M14.5 6L8.5 12l6 6", 2.2],
  right: ["M9.5 6l6 6-6 6", 2.2],
  edit: ["M21.2 6.8a2.8 2.8 0 0 0-4-4L3.8 16.2a2 2 0 0 0-.5.8L2 21.4a.5.5 0 0 0 .6.6L7 20.7a2 2 0 0 0 .8-.5zM15 5l4 4", 2],
  close: ["M18 6L6 18M6 6l12 12", 2],
  delete: ["M3 6h18M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2M10 11v6M14 11v6", 2],
  smaller: ["M5 12h14", 2],
  larger: ["M5 12h14M12 5v14", 2],
  save: ["M12 4v11M7 10.5l5 5 5-5M4 20h16", 2],
  send: ["M5 12l7-7 7 7M12 19V5", 2],
  key: ["M2.6 17.4A2 2 0 0 0 2 18.8V21a1 1 0 0 0 1 1h3a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h1a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h.2a2 2 0 0 0 1.4-.6l.8-.8a6.5 6.5 0 1 0-4-4zM16.5 7.5v.01", 2],
  shown: ["M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12zM15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0z", 2],
  hidden: ["M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12zM15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM4 4l16 16", 2],
  grip: ["M9 5v.01M9 12v.01M9 19v.01M15 5v.01M15 12v.01M15 19v.01", 3],
  expand: ["M15 3h6v6M21 3l-7 7M3 21l7-7M9 21H3v-6", 2],
  panel: ["M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM15 3v18", 2],
  tab: ["M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM3 9h18", 2],
  outside: ["M15 3h6v6M10 14L21 3M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6", 2],
  file: ["M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5", 2],
  noPicture: ["M2 2l20 20M10.41 10.41a2 2 0 1 1-2.83-2.83M13.5 13.5L6 21M18 12l3 3M3.59 3.59A1.99 1.99 0 0 0 3 5v14a2 2 0 0 0 2 2h14c.55 0 1.05-.22 1.41-.59M21 15V5a2 2 0 0 0-2-2H9", 2],
  interact: ["M4.037 4.688a.495.495 0 0 1 .651-.651l16 6.5a.5.5 0 0 1-.063.947l-6.124 1.58a2 2 0 0 0-1.438 1.435l-1.579 6.126a.5.5 0 0 1-.947.063z", 2],
  turns: ["M16.466 7.5C15.643 4.237 13.952 2 12 2 9.239 2 7 6.477 7 12s2.239 10 5 10c.342 0 .677-.069 1-.2M15.194 13.707l3.814 1.86-1.86 3.814M19 15.57c-1.804.885-4.274 1.43-7 1.43-5.523 0-10-2.239-10-5s4.477-5 10-5c4.838 0 8.873 1.718 9.8 4", 2],
  play: ["M6 4.75a1.25 1.25 0 0 1 1.9-.107l11.25 7.25a1.25 1.25 0 0 1 0 2.114L7.9 21.257A1.25 1.25 0 0 1 6 20.2V4.75z", 2],
  volume: ["M11 5L6 9H2v6h4l5 4V5zM15.54 8.46a5 5 0 0 1 0 7.07M19.07 4.93a10 10 0 0 1 0 14.14", 2],
  muted: ["M11 5L6 9H2v6h4l5 4V5zM22 9l-6 6M16 9l6 6", 2],
  audio: ["M4 10v4M8 7v10M12 4v16M16 7v10M20 10v4", 2],
  noFile: ["M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5M9.75 12.25l4.5 4.5M14.25 12.25l-4.5 4.5", 2],
  copy: ["M10 8h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H10a2 2 0 0 1-2-2V10a2 2 0 0 1 2-2zM4 16a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2", 2],
  reply: ["M20 18v-2a4 4 0 0 0-4-4H4M9 17l-5-5 5-5", 2],
  annotate: ["M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2zM12 7v6M9 10h6", 2],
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

export function isNewTab(event?: Event): boolean {
  return !!event && ("metaKey" in event || "ctrlKey" in event) && ((event as MouseEvent).metaKey || (event as MouseEvent).ctrlKey);
}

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

export function iconButton(name: IconName, label: string, act: (event: MouseEvent) => void): HTMLButtonElement {
  const onclick = (event: MouseEvent) => {
    const isTheRestOfADoubleClick = event.detail > 1;
    if (!isTheRestOfADoubleClick) act(event);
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
