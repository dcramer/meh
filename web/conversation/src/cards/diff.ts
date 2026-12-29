import { diff as drawDiff } from "../markdown-view.ts";
import type { Component, Files } from "./component.ts";
import { cut, fromWords } from "./text-loader.ts";

export const diff: Component<Files> = {
  draws: (block, its) => fromWords(block, its, (text) => drawDiff(cut(text, its.most))),
};
