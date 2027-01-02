import mermaid, { MermaidError } from "mermaid";
import type { Look } from "../proto.ts";
import { type Inks, engrave } from "./engrave.ts";
import { type MermaidSurface, inksOf, themeVariablesOf } from "./theme.ts";

type RenderRequest = {
  type: "mermaid-render";
  id: number;
  source: string;
  look: Look;
  surface?: MermaidSurface;
};

const COMPACT = { minNodeWidth: 0, nodeSpacing: 28, rankSpacing: 36 };
const FACE = document.querySelector("style")?.textContent ?? "";

let renderSeq = 0;
let queue: Promise<void> = Promise.resolve();

function errorSummary(error: unknown): string {
  const raw = error instanceof Error ? error.message : String(error ?? "Syntax error");
  const lines = raw
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  const summary = lines.slice(0, 2).join(" — ") || "Syntax error";
  return summary.length > 240 ? `${summary.slice(0, 237)}...` : summary;
}

function errorKindOf(error: unknown): "syntax" | "render" {
  if (error instanceof MermaidError) return "syntax";
  const name = error instanceof Error ? error.name : "";
  if (/syntax|parse|mermaid/i.test(name)) return "syntax";
  const message = error instanceof Error ? error.message : String(error ?? "");
  if (/parse|syntax|unknown diagram|no diagram type|expected /i.test(message)) return "syntax";
  return "render";
}

function finish(svg: string, size: { width: number; height: number }, inks: Inks) {
  const root = new DOMParser().parseFromString(svg, "image/svg+xml").documentElement as unknown as SVGSVGElement;
  if (root.localName !== "svg") throw new Error("The diagram isn't valid SVG");
  const { width: boxWidth, height: boxHeight } = root.viewBox.baseVal;
  const [width, height] = [Math.ceil(size.width || boxWidth || 300), Math.ceil(size.height || boxHeight || 150)];
  for (const [name, value] of Object.entries({ width, height, "font-weight": 500 })) root.setAttribute(name, String(value));
  engrave(root, inks);
  const face = document.createElementNS("http://www.w3.org/2000/svg", "style");
  face.textContent = FACE;
  root.prepend(face);
  return { svg: new XMLSerializer().serializeToString(root), width, height };
}

async function handleRender({ id, source, look, surface }: RenderRequest) {
  try {
    await document.fonts.load("500 14px Shantell Sans");
    mermaid.initialize({
      startOnLoad: false,
      securityLevel: "strict",
      suppressErrorRendering: true,
      theme: "base",
      output: { cssVariables: false },
      flowchart: COMPACT,
      state: COMPACT,
      sequence: { width: 110, height: 42, actorMargin: 60, mirrorActors: false },
      gantt: { useWidth: 760, fontSize: 12, sectionFontSize: 12, axisFormat: "%b %-d" },
      themeVariables: themeVariablesOf(look, surface ?? "deep"),
    });
    const result = await mermaid.render(`meh-mermaid-${++renderSeq}`, source);
    const drawn = finish(result.svg, result, inksOf(look, surface));
    parent.postMessage({ type: "mermaid-result", id, ...drawn }, "*");
  } catch (error) {
    parent.postMessage({ type: "mermaid-result", id, errorKind: errorKindOf(error), error: errorSummary(error) }, "*");
  } finally {
    document.body?.replaceChildren();
  }
}

addEventListener("message", ({ source, data }) => {
  if (source !== parent || typeof data !== "object" || data === null) return;
  const message = data as Partial<RenderRequest>;
  if (message.type === "mermaid-render" && typeof message.id === "number" && typeof message.source === "string" && message.look) {
    queue = queue.then(() => handleRender(message as RenderRequest));
  }
});

parent.postMessage({ type: "mermaid-ready" }, "*");
