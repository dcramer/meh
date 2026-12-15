// The only way this page makes elements. Text goes in as text nodes, so nothing an
// agent, a tool or a server writes can become markup.

type Props = {
  class?: string;
  title?: string;
  label?: string;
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
  if (props.hidden) node.hidden = true;
  if (props.onclick) node.addEventListener("click", props.onclick as EventListener);
  if (node instanceof HTMLButtonElement) node.type = "button";
  node.append(...children.filter((child): child is Node | string => !!child));
  return node;
}

type IconName = keyof typeof ICONS;

const ICONS = {
  steps: ["M4 7h16M4 12h10M4 17h13", 2],
  subthread: ["M6 4v8a4 4 0 0 0 4 4h8M14 12l4 4-4 4", 2],
  run: ["M5 7l5 5-5 5M12 17h7", 2],
  done: ["M5 12l5 5 9-10", 2.4],
  failed: ["M6 6l12 12M18 6L6 18", 2.6],
  paused: ["M8.4 6v12M15.6 6v12", 3.6],
  pull: ["M7 8.5v7M7 8.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM7 20.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM17 15.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM17 15.5V9a3 3 0 0 0-3-3h-2", 2],
  model: ["M4 8h13M14 5l3 3-3 3M20 16H7M10 13l-3 3 3 3", 2],
  note: ["M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 11.5v4.5M12 8v.01", 2],
  down: ["M12 5v13M6 12.5l6 6 6-6", 2.2],
} as const;

const LABELS: Partial<Record<IconName | "running", string>> = {
  running: "Running",
  failed: "Failed",
  paused: "Paused",
};

/** One mark per state (V7). Only marks have a colour, never the words beside them (V1). */
export function icon(name: IconName | "running"): SVGSVGElement {
  const svg = make("svg", { width: "14", height: "14", viewBox: "0 0 24 24", class: `icon is-${name}` });
  const label = LABELS[name];
  if (label) {
    svg.setAttribute("role", "img");
    svg.setAttribute("aria-label", label);
  } else {
    svg.setAttribute("aria-hidden", "true");
  }
  if (name === "running") {
    svg.append(make("circle", { cx: "12", cy: "12", r: "9", "stroke-width": "3.6", "stroke-dasharray": "36 20" }));
  } else {
    const [d, width] = ICONS[name];
    // A length of 1, so a style can draw it without knowing how long it is.
    svg.append(make("path", { d, "stroke-width": String(width), pathLength: "1" }));
  }
  return svg;
}

export function make<K extends keyof SVGElementTagNameMap>(tag: K, attributes: Record<string, string>) {
  const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, value);
  return node;
}
