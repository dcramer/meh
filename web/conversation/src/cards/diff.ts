import { diff as drawDiff } from "../markdown-view.ts";
import { sourceFromIts } from "../replies/targets.ts";
import { registerCodeTarget } from "../replies/text.ts";
import type { Component, Files } from "./component.ts";
import { cut, fromWords } from "./text-loader.ts";

export const diff: Component<Files> = {
  draws: (block, its) => {
    const source = sourceFromIts(its);
    return fromWords(block, its, (text) => {
      const node = drawDiff(cut(text, its.most));
      if (source) registerCodeTarget(node, source);
      return node;
    });
  },
};
