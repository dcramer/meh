import { el } from "../dom.ts";
import { MarkdownView, type Send } from "../markdown-view.ts";
import type { Block } from "../proto.ts";
import type { Component, Files } from "./component.ts";
import { fromWords } from "./words.ts";

function drawn(text: string, send: Send): HTMLElement {
  const view = new MarkdownView(send, { linkFiles: false });
  view.update(text);
  return view.el;
}

export const prose: Component<Files | Extract<Block, { type: "text" }>> = {
  draws: (block, its) =>
    block.type === "text"
      ? el("div", { class: "preview prose" }, drawn(block.text, its.send))
      : fromWords(block, its, (text) => el("div", { class: "prose" }, drawn(text, its.send))),
};
