import { el } from "../dom.ts";
import { mermaidBlock } from "../mermaid/view.ts";
import { sourceFromIts } from "../replies/targets.ts";
import { registerCardTarget, registerCodeTarget } from "../replies/text.ts";
import type { Component, Files } from "./component.ts";
import { drawCode } from "./code.ts";
import { fromWords } from "./text-loader.ts";

export const mermaidCard: Component<Files> = {
  draws: (block, its) => {
    const source = sourceFromIts(its);
    return fromWords(block, its, (text) => {
      if (!its.mermaid || !text.trim()) {
        const pre = drawCode(text, its.most);
        if (source) registerCodeTarget(pre, source);
        return pre;
      }
      const box = mermaidBlock(text, its.send, {
        title: its.isWhole ? its.name : undefined,
        context: its.mermaid,
        isWhole: its.isWhole,
        inCard: !its.isWhole,
      });
      if (source) {
        const pre = box.querySelector<HTMLElement>("pre.code");
        const stage = box.querySelector<HTMLElement>(".mermaid-stage");
        if (pre) registerCodeTarget(pre, source);
        if (stage) registerCardTarget(stage, source);
      }
      return its.isWhole ? el("div", { class: "mermaid-file" }, box) : box;
    });
  },
};
