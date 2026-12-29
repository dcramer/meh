import { el } from "../dom.ts";
import { sourceFromIts } from "../replies/targets.ts";
import { registerCodeTarget } from "../replies/text.ts";
import type { Component, Files, Most } from "./component.ts";
import { cut, fromWords } from "./text-loader.ts";

export const drawCode = (text: string, most: Most) => el("pre", { class: "code" }, cut(text, most));

export const code: Component<Files> = {
  draws: (block, its) => {
    const source = sourceFromIts(its);
    return fromWords(block, its, (text) => {
      const node = drawCode(text, its.most);
      if (source) registerCodeTarget(node, source);
      return node;
    });
  },
};
