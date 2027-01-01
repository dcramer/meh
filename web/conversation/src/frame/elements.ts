import { ICONS, type IconName } from "./icons.ts";
import { PR_STATUS, type PrStatusName } from "./pr-status.ts";

const SVG_NS = "http://www.w3.org/2000/svg";

const SHEET = new CSSStyleSheet();
SHEET.replaceSync(
  ":host{display:inline-flex;align-items:center;justify-content:center;width:1em;height:1em;vertical-align:-.125em;flex:none}" +
    ":host([hidden]){display:none!important}" +
    "svg{display:block;width:100%;height:100%;fill:currentColor}" +
    ".dot{display:block;width:75%;height:75%;border-radius:50%;background:currentColor}" +
    ".ring{fill:none;stroke:currentColor;stroke-width:3.2}" +
    ".working{animation:flash 2.4s ease-in-out infinite alternate}" +
    ".later{stroke-dasharray:.1 .0667;stroke-dashoffset:.05;stroke-linecap:butt}" +
    "@keyframes flash{to{opacity:.3}}" +
    "@media (prefers-reduced-motion:reduce){.working{animation:none}}",
);

const THREAD_STATE = {
  needs_you: ["dot", "needs-you", "Needs you"],
  failed: ["dot", "failed", "Failed"],
  unread: ["dot", "news", "Unread"],
  working: ["working", "text", "Working"],
  later: ["later", "quiet", "Later"],
  quiet: ["quiet", "quiet", ""],
} as const;

const svgElement = (tag: string, attrs: Record<string, string>) => {
  const it = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) it.setAttribute(k, v);
  return it;
};

const makeSvg = (d: string) => {
  const svg = svgElement("svg", { viewBox: "0 0 24 24" });
  svg.append(svgElement("path", { d }));
  return svg;
};

const makeRing = (kind: "working" | "later") => {
  const svg = svgElement("svg", { viewBox: "0 0 24 24", class: `ring ${kind}` });
  svg.append(svgElement("circle", { cx: "12", cy: "12", r: "10.4", pathLength: "1" }));
  return svg;
};

const applyLabel = (element: Element, host: Element, defaultLabel: string) => {
  const explicit = host.getAttribute("label");
  const text = explicit ?? defaultLabel;
  if (!text || host.getAttribute("aria-hidden") === "true" || host.hasAttribute("aria-label")) {
    element.setAttribute("aria-hidden", "true");
  } else {
    element.setAttribute("role", "img");
    element.setAttribute("aria-label", text);
  }
};

const setAttr = (element: Element, name: string, value: string | null) =>
  value === null ? element.removeAttribute(name) : element.setAttribute(name, value);

class MehIconElement extends HTMLElement {
  static observedAttributes = ["name", "label", "aria-label", "aria-hidden"];
  #shadow: ShadowRoot;

  constructor() {
    super();
    this.#shadow = this.attachShadow({ mode: "open" });
    this.#shadow.adoptedStyleSheets = [SHEET];
  }

  get name() {
    return this.getAttribute("name");
  }
  set name(value: string | null) {
    setAttr(this, "name", value);
  }
  get label() {
    return this.getAttribute("label");
  }
  set label(value: string | null) {
    setAttr(this, "label", value);
  }

  connectedCallback() {
    this.#render();
  }
  attributeChangedCallback() {
    this.#render();
  }

  #render() {
    const name = this.getAttribute("name");
    if (!name || !Object.hasOwn(ICONS, name)) return this.#shadow.replaceChildren();
    const svg = makeSvg(ICONS[name as IconName]);
    applyLabel(svg, this, "");
    this.#shadow.replaceChildren(svg);
  }
}

class MehMarkElement extends HTMLElement {
  static observedAttributes = ["state", "pr", "draft", "label", "aria-label", "aria-hidden"];
  #shadow: ShadowRoot;

  constructor() {
    super();
    this.#shadow = this.attachShadow({ mode: "open" });
    this.#shadow.adoptedStyleSheets = [SHEET];
  }

  get state() {
    return this.getAttribute("state");
  }
  set state(value: string | null) {
    setAttr(this, "state", value);
  }
  get pr() {
    return this.getAttribute("pr");
  }
  set pr(value: string | null) {
    setAttr(this, "pr", value);
  }
  get draft() {
    return this.hasAttribute("draft");
  }
  set draft(value: boolean) {
    this.toggleAttribute("draft", value);
  }
  get label() {
    return this.getAttribute("label");
  }
  set label(value: string | null) {
    setAttr(this, "label", value);
  }

  connectedCallback() {
    this.#render();
  }
  attributeChangedCallback() {
    this.#render();
  }

  #render() {
    const pr = this.getAttribute("pr");
    if (pr !== null) {
      if (!Object.hasOwn(PR_STATUS, pr)) return this.#shadow.replaceChildren();
      const [icon, color, says] = PR_STATUS[pr as PrStatusName];
      const isDraft = this.hasAttribute("draft");
      const iconName: IconName = isDraft && pr !== "conflicts" ? "git-pull-request-draft" : icon;
      const defaultLabel = isDraft && pr !== "draft" ? `Draft, ${says[0]!.toLowerCase()}${says.slice(1)}` : says;
      const svg = makeSvg(ICONS[iconName]);
      svg.style.color = `var(--meh-${color})`;
      applyLabel(svg, this, defaultLabel);
      return this.#shadow.replaceChildren(svg);
    }
    const state = this.getAttribute("state");
    if (!state || !Object.hasOwn(THREAD_STATE, state)) return this.#shadow.replaceChildren();
    const [kind, color, defaultLabel] = THREAD_STATE[state as keyof typeof THREAD_STATE];
    if (kind === "quiet") return this.#shadow.replaceChildren();
    const it = kind === "dot" ? Object.assign(document.createElement("span"), { className: "dot" }) : makeRing(kind);
    it.style.color = `var(--meh-${color})`;
    applyLabel(it, this, defaultLabel);
    this.#shadow.replaceChildren(it);
  }
}

if (!customElements.get("meh-icon")) customElements.define("meh-icon", MehIconElement);
if (!customElements.get("meh-mark")) customElements.define("meh-mark", MehMarkElement);
