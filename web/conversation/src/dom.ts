import { ICONS, type IconName as DrawnName } from "./icons.ts";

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

export type IconName = DrawnName | keyof typeof DRAWINGS;

const DRAWINGS = {
  steps: "list",
  run: "terminal",
  done: "check",
  failed: "x",
  paused: "pause",
  told: "arrow-right",
  heard: "arrow-left",
  artifact: "layout-grid",
  stopped: "square",
  model: "arrow-left-right",
  note: "info",
  down: "arrow-down",
  older: "chevron-up",
  newer: "chevron-down",
  search: "search",
  wait: "clock",
  goal: "target",
  opens: "chevron-right",
  left: "chevron-left",
  right: "chevron-right",
  edit: "pencil",
  close: "x",
  delete: "trash",
  smaller: "minus",
  larger: "plus",
  save: "download",
  send: "arrow-up",
  key: "key-round",
  shown: "eye",
  hidden: "eye-off",
  grip: "grip-vertical",
  expand: "maximize-2",
  diagram: "network",
  source: "code-xml",
  panel: "panel-right",
  tab: "panel-top",
  outside: "external-link",
  noPicture: "image-off",
  interact: "mouse-pointer-2",
  turns: "rotate-3d",
  volume: "volume-2",
  muted: "volume-x",
  audio: "audio-lines",
  noFile: "file-x",
  annotate: "message-square-plus",
} as const satisfies Record<string, DrawnName>;

const FILLED_LOGOS: Record<string, readonly [paths: readonly string[], evenOdd?: boolean]> = {
  "agent-claude": [["m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z"]],
  "agent-codex": [["M8.086.457a6.105 6.105 0 013.046-.415c1.333.153 2.521.72 3.564 1.7a.117.117 0 00.107.029c1.408-.346 2.762-.224 4.061.366l.063.03.154.076c1.357.703 2.33 1.77 2.918 3.198.278.679.418 1.388.421 2.126a5.655 5.655 0 01-.18 1.631.167.167 0 00.04.155 5.982 5.982 0 011.578 2.891c.385 1.901-.01 3.615-1.183 5.14l-.182.22a6.063 6.063 0 01-2.934 1.851.162.162 0 00-.108.102c-.255.736-.511 1.364-.987 1.992-1.199 1.582-2.962 2.462-4.948 2.451-1.583-.008-2.986-.587-4.21-1.736a.145.145 0 00-.14-.032c-.518.167-1.04.191-1.604.185a5.924 5.924 0 01-2.595-.622 6.058 6.058 0 01-2.146-1.781c-.203-.269-.404-.522-.551-.821a7.74 7.74 0 01-.495-1.283 6.11 6.11 0 01-.017-3.064.166.166 0 00.008-.074.115.115 0 00-.037-.064 5.958 5.958 0 01-1.38-2.202 5.196 5.196 0 01-.333-1.589 6.915 6.915 0 01.188-2.132c.45-1.484 1.309-2.648 2.577-3.493.282-.188.55-.334.802-.438.286-.12.573-.22.861-.304a.129.129 0 00.087-.087A6.016 6.016 0 015.635 2.31C6.315 1.464 7.132.846 8.086.457zm-.804 7.85a.848.848 0 00-1.473.842l1.694 2.965-1.688 2.848a.849.849 0 001.46.864l1.94-3.272a.849.849 0 00.007-.854l-1.94-3.393zm5.446 6.24a.849.849 0 000 1.695h4.848a.849.849 0 000-1.696h-4.848z"], true],
  "agent-antigravity": [["M21.751 22.607c1.34 1.005 3.35.335 1.508-1.508C17.73 15.74 18.904 1 12.037 1 5.17 1 6.342 15.74.815 21.1c-2.01 2.009.167 2.511 1.507 1.506 5.192-3.517 4.857-9.714 9.715-9.714 4.857 0 4.522 6.197 9.714 9.715z"], true],
  "system-mac": [["M12.152 6.896c-.948 0-2.415-1.078-3.96-1.04-2.04.027-3.91 1.183-4.961 3.014-2.117 3.675-.546 9.103 1.519 12.09 1.013 1.454 2.208 3.09 3.792 3.039 1.52-.065 2.09-.987 3.935-.987 1.831 0 2.35.987 3.96.948 1.637-.026 2.676-1.48 3.676-2.948 1.156-1.688 1.636-3.325 1.662-3.415-.039-.013-3.182-1.221-3.22-4.857-.026-3.04 2.48-4.494 2.597-4.559-1.429-2.09-3.623-2.324-4.39-2.376-2-.156-3.675 1.09-4.61 1.09zM15.53 3.83c.843-1.012 1.4-2.427 1.245-3.83-1.207.052-2.662.805-3.532 1.818-.78.896-1.454 2.338-1.273 3.714 1.338.104 2.715-.688 3.559-1.701"]],
  "system-linux": [[
    "M12 1C9.1 1 7.3 3.1 7.3 6c0 2.4-.4 3.7-1.8 5.8C4 14 3.2 15.8 3.2 17.6c0 .7.1 1.3.3 1.9h17c.2-.6.3-1.2.3-1.9 0-1.8-.8-3.6-2.3-5.8-1.4-2.1-1.8-3.4-1.8-5.8 0-2.9-1.8-5-4.7-5zM10.2 4.3a1.15 1.4 0 1 0 .001 0zM13.8 4.3a1.15 1.4 0 1 0 .001 0zM12 10.2c-1.4 0-2.3.7-3 2.2-.9 1.9-1.5 3.4-1.5 5.1 0 2.7 1.7 4 4.5 4s4.5-1.3 4.5-4c0-1.7-.6-3.2-1.5-5.1-.7-1.5-1.6-2.2-3-2.2z",
    "M5.6 17.3c-.7 0-1.1.5-1.5 1.2l-1.7 1.7c-.7.8-.3 1.7.7 2l3.7.9c1.6.4 3-.5 3-1.9 0-.7-.3-1.3-.8-1.9l-1.5-1.5c-.6-.4-1.2-.5-1.9-.5zM18.4 17.3c.7 0 1.1.5 1.5 1.2l1.7 1.7c.7.8.3 1.7-.7 2l-3.7.9c-1.6.4-3-.5-3-1.9 0-.7.3-1.3.8-1.9l1.5-1.5c.6-.4 1.2-.5 1.9-.5z",
  ], true],
  "system-windows": [["M2 2h9.5v9.5H2zM12.5 2H22v9.5h-9.5zM2 12.5h9.5V22H2zM12.5 12.5H22V22h-9.5z"]],
  "system-wsl": [[
    "M9.5 0.35C12.26 0.35 13.97 2.35 13.97 5.1C13.97 7.38 14.35 8.61 15.68 10.61C15.93 10.98 16.16 11.35 16.38 11.7H12.59C12.51 11.53 12.43 11.36 12.35 11.18C11.69 9.76 10.83 9.09 9.5 9.09C8.17 9.09 7.32 9.76 6.65 11.18C5.8 12.98 5.22 14.41 5.22 16.02C5.22 16.12 5.23 16.22 5.23 16.32L6.65 17.74C6.7 17.8 6.75 17.86 6.8 17.92H11.7V20.17C11.63 19.98 11.59 19.77 11.59 19.54C11.59 19.52 11.59 19.51 11.59 19.49C11 19.71 10.3 19.83 9.5 19.83C8.7 19.83 8 19.71 7.41 19.49C7.41 19.51 7.41 19.52 7.41 19.54C7.41 20.87 6.08 21.73 4.56 21.34L1.04 20.49C0.09 20.2 -.28 19.35 0.38 18.59L1.34 17.63C1.21 17.16 1.14 16.67 1.14 16.12C1.14 14.41 1.9 12.7 3.33 10.61C4.66 8.61 5.03 7.38 5.03 5.1C5.03 2.35 6.74 0.35 9.5 0.35ZM11.21 3.48C10.61 3.49 10.12 4.08 10.12 4.82C10.12 5.55 10.61 6.14 11.21 6.14C11.81 6.14 12.3 5.55 12.3 4.82C12.3 4.08 11.81 3.49 11.21 3.48ZM7.79 3.48C7.19 3.49 6.7 4.08 6.7 4.82C6.7 5.55 7.19 6.14 7.79 6.14C8.39 6.14 8.88 5.55 8.88 4.82C8.88 4.08 8.39 3.49 7.79 3.48Z",
    "M13.2 13.2h4.9v4.9h-4.9zM19.1 13.2H24v4.9h-4.9zM13.2 19.1h4.9V24h-4.9zM19.1 19.1H24V24h-4.9z",
  ], true],
};

const OUTLINES = {
  running: "Running",
  background: "In the background",
  doing: "Doing now",
  pending: "Not started",
  later: "Goes on later",
} as const;

const isDrawn = (name: string): name is DrawnName => Object.hasOwn(ICONS, name);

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
    svg.append(make("path", { d: ICONS[isDrawn(name) ? name : DRAWINGS[name]] }));
  }
  return svg;
}

export function badgeIcon(name: string): SVGSVGElement {
  const filled = Object.hasOwn(FILLED_LOGOS, name) ? FILLED_LOGOS[name] : undefined;
  if (filled) {
    const [paths, evenOdd] = filled;
    const svg = make("svg", {
      width: String(ICON_ACROSS),
      height: String(ICON_ACROSS),
      viewBox: "0 0 24 24",
      class: `icon is-${name}`,
      ...(evenOdd && { "fill-rule": "evenodd" }),
    });
    svg.setAttribute("aria-hidden", "true");
    for (const d of paths) svg.append(make("path", { d }));
    return svg;
  }
  return icon(isDrawn(name) ? name : "puzzle");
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
