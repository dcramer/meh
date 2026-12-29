import { el } from "../dom.ts";
import { sourceFromIts } from "../replies/targets.ts";
import { registerTableTarget } from "../replies/text.ts";
import type { Component, Files, Most } from "./component.ts";
import { fromWords } from "./text-loader.ts";

export function readRows(text: string, separator: string, most: Most): string[][] {
  const rows: string[][] = [[]];
  let cell = "";
  let quoted = false;
  for (let i = 0; i < text.length && rows.length <= most.rows + 2; i++) {
    const char = text[i]!;
    if (quoted) {
      if (char !== '"') cell += char;
      else if (text[i + 1] === '"') cell += text[++i];
      else quoted = false;
    } else if (char === '"' && !cell) quoted = true;
    else if (char === separator) {
      rows.at(-1)!.push(cell);
      cell = "";
    } else if (char === "\n") {
      rows.at(-1)!.push(cell.replace(/\r$/, ""));
      cell = "";
      rows.push([]);
    } else cell += char;
  }
  if (cell || rows.at(-1)!.length) rows.at(-1)!.push(cell);
  return rows.filter((row) => row.length > 0);
}

export function drawRows(rows: string[][], most: Most): HTMLElement {
  const [head = [], ...body] = rows;
  const numeric = head.map((_, i) => body.length > 0 && body.every((row) => !row[i] || /^[-−+]?[\d.,]+%?$/.test(row[i]!)));
  const row = (tag: "th" | "td", cells: string[]) =>
    el("tr", {}, ...head.map((_, i) => el(tag, { class: numeric[i] ? "number" : "" }, cells[i] ?? "")));
  return el(
    "div",
    { class: "wide" },
    el("table", {}, el("thead", {}, row("th", head)), el("tbody", {}, ...body.slice(0, most.rows).map((cells) => row("td", cells)))),
    body.length > most.rows && el("p", { class: "more" }, `These are the first ${most.rows} rows.`),
  );
}

export const table: Component<Files> = {
  draws(block, its) {
    const separator = /tab-sep/i.test(block.mime) ? "\t" : ",";
    const source = sourceFromIts(its);
    return fromWords(block, its, (text) => {
      const node = drawRows(readRows(text, separator, its.most), its.most);
      if (source) registerTableTarget(node, source);
      return node;
    });
  },
};
