import { diff as drawDiff } from "../markdown-view.ts";
import { sourceFromIts } from "../replies/targets.ts";
import { registerCodeTarget } from "../replies/text.ts";
import type { Component, Files, Most } from "./component.ts";
import { drawFirstLines, fromWords } from "./text-loader.ts";

export const drawChanges = (text: string, most: Most) => drawFirstLines(text, most, drawDiff);

export const diff: Component<Files> = {
  draws: (block, its) => {
    const source = sourceFromIts(its);
    return fromWords(block, its, (text) => {
      const node = drawChanges(text, its.most);
      if (source) registerCodeTarget(node, source);
      return node;
    });
  },
};
