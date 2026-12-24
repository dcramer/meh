import { el, icon } from "./dom.ts";
import type { FileLink } from "./items.ts";
import { target } from "./markdown.ts";
import { drawCleared, wentWithThread } from "./missing.ts";
import type { Send } from "./markdown-view.ts";
import { bytes } from "./words.ts";

export function drawFiles(files: FileLink[], { send }: { send: Send }): HTMLElement {
  return el("div", { class: "files" }, ...files.map((file) => {
    if (wentWithThread(file)) return drawCleared(file.name, "noFile");
    const to = target(file.uri);
    const path = to && "path" in to ? to.path : null;
    const size = file.bytes === undefined ? "" : bytes(file.bytes);
    const about = [icon("file"), el("span", { class: "name" }, file.name), size && el("span", { class: "size" }, size)];
    if (!path) return el("span", { class: "file" }, ...about);
    return el("button", { class: "file", title: path, label: [file.name, size].filter(Boolean).join(", "), onclick: () => send({ call: "openPanel", name: "file", detail: path }) }, ...about);
  }));
}
