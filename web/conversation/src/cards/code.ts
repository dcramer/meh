import { el } from "../dom.ts";
import type { Component, Files, Most } from "./component.ts";
import { cut, fromWords } from "./text-loader.ts";

export const drawCode = (text: string, most: Most) => el("pre", { class: "code" }, cut(text, most));

export const code: Component<Files> = {
  draws: (block, its) => fromWords(block, its, (text) => drawCode(text, its.most)),
};
