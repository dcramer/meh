import { el, iconButton, name, setIcon } from "../dom.ts";
import { type Folds, type Send, codeBlock } from "../markdown-view.ts";
import { type MermaidErrorKind, type MermaidRenderResult, type MermaidRenderer, svgToDataUrl } from "./renderer.ts";
import type { MermaidSurface } from "./signature.ts";

export interface DiagramPreview {
  svg: string;
  width: number;
  height: number;
  title: string;
  source: string;
  surface: MermaidSurface;
}

export type OpenDiagram = (diagram: DiagramPreview, from: HTMLElement) => void;

export interface MermaidContext {
  renderer: MermaidRenderer;
  openDiagram?: OpenDiagram;
}

export interface MermaidBlockOptions {
  title?: string;
  folds?: Folds;
  context: MermaidContext;
  isWhole?: boolean;
  inCard?: boolean;
  surface?: MermaidSurface;
}

const MAX_INLINE_HEIGHT = 640;
const MAX_CARD_HEIGHT = 220;

function errorLabelOf(kind: MermaidErrorKind): string {
  switch (kind) {
    case "syntax":
      return "Syntax error";
    case "timeout":
      return "Took too long to draw";
    case "too_large":
      return "Too large to draw";
    case "unavailable":
    case "render":
      return "Couldn't draw diagram";
  }
}

export function mermaidBlock(text: string, send: Send, options: MermaidBlockOptions): HTMLElement {
  const { folds, context, isWhole = false, inCard = false, surface = "deep" } = options;
  let current = { text, title: options.title };
  let isCodePicked = false;
  let rendered: Extract<MermaidRenderResult, { svg: string }> | null = null;
  let requestSeq = 0;

  const pickCode = (isCode: boolean) => {
    isCodePicked = isCode;
    sync();
  };
  const flip = iconButton("source", "Show code", () => pickCode(!isCodePicked));
  const errorBadge = el("span", { class: "mermaid-err", hidden: true });

  const img = el("img", { class: "mermaid-img" });
  img.draggable = false;
  const canvas = el("button", {
    class: "mermaid-canvas",
    title: "Expand diagram",
    onclick: () => {
      if (!rendered) return;
      const { svg, width, height } = rendered;
      context.openDiagram?.({ svg, width, height, title: current.title || "Diagram", source: current.text, surface }, canvas);
    },
  }, img);
  const stage = el("div", { class: "mermaid-stage", hidden: true }, canvas);

  const nameIt = () => {
    img.alt = current.title ? `Mermaid diagram: ${current.title}` : "Mermaid diagram";
    canvas.setAttribute("aria-label", current.title ? `Expand ${current.title}` : "Expand diagram");
  };

  const box = codeBlock(text, inCard ? "" : "mermaid", send, inCard ? undefined : options.title, folds, {
    acts: [flip],
    showCode: () => pickCode(true),
    changed: (nextText, nextTitle) => {
      const isSame = nextText === current.text;
      current = { text: nextText, title: inCard ? current.title : nextTitle };
      nameIt();
      if (!isSame) requestRender(false);
    },
  });
  box.classList.add("is-mermaid");
  if (isWhole) box.classList.add("is-whole");
  const scroll = box.querySelector<HTMLElement>(".code-scroll")!;
  scroll.before(stage);
  box.querySelector(".code-acts")!.before(errorBadge);
  if (inCard) {
    box.classList.add("in-card");
    box.querySelector(".copy")!.remove();
  }

  const sync = () => {
    const showsDiagram = rendered !== null && !isCodePicked;
    stage.hidden = !showsDiagram;
    scroll.hidden = showsDiagram;
    flip.hidden = rendered === null;
    setIcon(flip, showsDiagram ? "source" : "diagram");
    name(flip, showsDiagram ? "Show code" : "Show diagram");
  };

  const apply = (result: MermaidRenderResult) => {
    rendered = "svg" in result ? result : null;
    errorBadge.hidden = "svg" in result;
    if ("svg" in result) {
      img.src = svgToDataUrl(result.svg);
      img.width = result.width;
      img.height = result.height;
      const maxHeight = isWhole ? Infinity : inCard ? MAX_CARD_HEIGHT : MAX_INLINE_HEIGHT;
      const width = Math.max(1, Math.round(result.width * Math.min(1, maxHeight / result.height)));
      canvas.style.setProperty("--mermaid-w", `${width}px`);
    } else {
      errorBadge.textContent = errorLabelOf(result.errorKind);
      errorBadge.title = result.error;
    }
    sync();
  };

  const requestRender = (keepsOld: boolean) => {
    const seq = ++requestSeq;
    const cached = context.renderer.peek(current.text, surface);
    if (cached) return apply(cached);
    if (!keepsOld) {
      rendered = null;
      errorBadge.hidden = true;
      sync();
    }
    void context.renderer.render(current.text, surface).then((result) => {
      if (seq === requestSeq) apply(result);
    });
  };

  nameIt();
  sync();
  const cached = context.renderer.peek(text, surface);
  if (cached) apply(cached);
  queueMicrotask(() => {
    if (!box.isConnected) return;
    context.renderer.watch(box, () => requestRender(true));
    if (!cached) requestRender(false);
  });
  return box;
}
