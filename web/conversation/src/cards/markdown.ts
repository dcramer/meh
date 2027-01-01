import { el } from "../dom.ts";
import { shownPathOf } from "../items.ts";
import { MarkdownView, type ResolveFile, type Send } from "../markdown-view.ts";
import type { MermaidContext } from "../mermaid/view.ts";
import type { BesideBlock, Block } from "../proto.ts";
import { sourceFromIts } from "../replies/targets.ts";
import { registerProseTarget } from "../replies/text.ts";
import type { Component, Files, Its } from "./component.ts";
import { fromWords } from "./text-loader.ts";

function resolveRelative(base: string, raw: string): string | null {
  const stripped = raw.split(/[?#]/)[0]!.replace(/:\d+(?:[:-]\d+)*$/, "").replace(/\\/g, "/");
  if (!stripped || stripped.startsWith("/") || stripped.startsWith("~/") || stripped === "~" || /^[a-z]:/i.test(stripped)) {
    return null;
  }
  const baseDir = base.replace(/\\/g, "/").split("/").slice(0, -1);
  const parts = [...baseDir];
  for (const seg of stripped.split("/")) {
    if (!seg || seg === ".") continue;
    if (seg === "..") {
      if (!parts.length) return null;
      parts.pop();
    } else {
      parts.push(seg);
    }
  }
  return parts.length ? parts.join("/") : null;
}

function resolverOf(block: Block, its: Pick<Its, "path" | "name" | "beside" | "send">): ResolveFile | undefined {
  if (!its.beside?.length) return undefined;
  const byPath = new Map<string, BesideBlock["at"]>();
  for (const one of its.beside) byPath.set(one.path, one.at);
  const base = shownPathOf(block) ?? its.path ?? its.name;
  return (rawPath) => {
    const resolved = resolveRelative(base, rawPath);
    const at = resolved ? byPath.get(resolved) : undefined;
    if (!at) return null;
    return () => its.send({ call: "openPanel", name: "attachment", detail: `${at.seq}/${at.index}` });
  };
}

function drawn(text: string, send: Send, resolveFile?: ResolveFile, mermaid?: MermaidContext): HTMLElement {
  const view = new MarkdownView(send, { linkFiles: !!resolveFile, sourceLines: true }, undefined, resolveFile, mermaid);
  view.update(text);
  return view.el;
}

export const prose: Component<Files | Extract<Block, { type: "text" }>> = {
  draws: (block, its) => {
    const resolveFile = resolverOf(block, its);
    const source = sourceFromIts(its);
    const wrap = (className: string, text: string) => {
      const node = el("div", { class: className }, drawn(text, its.send, resolveFile, its.mermaid));
      if (source) registerProseTarget(node, source);
      return node;
    };
    return block.type === "text"
      ? wrap("preview prose", block.text)
      : fromWords(block, its, (text) => wrap("prose", text));
  },
};
