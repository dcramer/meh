import { el } from "../dom.ts";
import type { Block } from "../proto.ts";
import { sourceFromIts } from "../replies/targets.ts";
import { registerCodeTarget, registerTableTarget } from "../replies/text.ts";
import { drawCode } from "./code.ts";
import type { Component, Files, Most } from "./component.ts";
import { drawRows } from "./table.ts";
import { fromWords } from "./text-loader.ts";

export function drawValue(value: unknown, most: Most): HTMLElement {
  const rows = asRows(value);
  return rows ? drawRows(rows, most) : drawCode(JSON.stringify(value, null, 2) ?? "null", most);
}

function asRows(value: unknown): string[][] | null {
  if (!Array.isArray(value) || value.length === 0) return null;
  const flat = (record: unknown) =>
    typeof record === "object" && record !== null && !Array.isArray(record) &&
    Object.values(record).every((cell) => typeof cell !== "object" || cell === null);
  if (!value.every(flat)) return null;
  const heads = [...new Set(value.slice(0, 50).flatMap((record) => Object.keys(record as object)))];
  if (heads.length === 0 || heads.length > 12) return null;
  return [heads, ...value.map((record) => heads.map((head) => String((record as Record<string, unknown>)[head] ?? "")))];
}

export function drawJson(text: string, most: Most, draw: (value: unknown) => Node): Node {
  try {
    return draw(JSON.parse(text));
  } catch {
    return drawCode(text, most);
  }
}

export const data: Component<Files | Extract<Block, { type: "structured" }>> = {
  draws(block, its) {
    const source = sourceFromIts(its);
    const register = (node: Node) => {
      if (!source || !(node instanceof HTMLElement)) return node;
      if (node.tagName === "PRE") registerCodeTarget(node, source, { includeLines: false });
      else registerTableTarget(node, source);
      return node;
    };
    const draw = (value: unknown) => register(drawValue(value, its.most));
    if (block.type === "structured") return el("div", { class: "preview" }, draw(block.value));
    return fromWords(block, its, (text) => register(drawJson(text, its.most, draw)));
  },
};
