// One card for everything an agent or a tool hands over (TC3), with a renderer per kind (TC4).

import type { AppFrames } from "./app-frame.ts";
import type { BlockRef } from "./bridge.ts";
import { drawChart, readChart } from "./chart.ts";
import { el } from "./dom.ts";
import { target } from "./markdown.ts";
import { MarkdownView, type Send, copied, diff } from "./markdown-view.ts";
import type { Block, Data } from "./proto.ts";

/** Longer than this and the rest is one click away, in the side panel. */
const PREVIEW = { lines: 200, rows: 50 };
const WHOLE = { lines: 50_000, rows: 5_000 };
/** Changes once at most: a page is either a conversation or one block. */
let most = PREVIEW;

export interface CardContext {
  send: Send;
  frames: AppFrames;
}

/** `by` is "From `cargo bench`", already drawn, or empty. */
export function drawCard(block: Block, ref: BlockRef, by: Node[], context: CardContext): HTMLElement {
  if (block.type === "app") return appCard(block, ref, context);
  const { send } = context;
  const name = nameOf(block);
  const preview = drawPreview(block, ref, context);

  const actions: HTMLButtonElement[] = [];
  const action = (label: string, onclick: (button: HTMLButtonElement) => void) => {
    const button = el("button", { onclick: () => onclick(button), label: `${label} ${name}` }, label);
    actions.push(button);
  };
  action("Open", () => open(block, ref, send));
  if (block.type !== "resource_link") {
    if (block.type !== "audio") action("Copy", (button) => copied(button, send, { call: "copyBlock", block: ref }));
    action("Save", () => send({ call: "saveBlock", block: ref }));
  }

  return el(
    "figure",
    { class: `card ${block.type}`, label: name },
    preview,
    el(
      "figcaption",
      {},
      el("span", { class: "about" }, el("span", { class: "name" }, name), by.length > 0 && el("span", { class: "by" }, ...by)),
      el("span", { class: "actions" }, ...actions),
    ),
  );
}

/** One block with all the room there is, and no card around it. */
export function drawWhole(block: Block, ref: BlockRef, context: CardContext): HTMLElement {
  most = WHOLE;
  const drawn = block.type === "app" ? context.frames.create(block, ref) : drawPreview(block, ref, context);
  return el(
    "div",
    { class: "whole", label: nameOf(block) },
    drawn ?? el("p", { class: "still" }, "This kind of file can't be shown here. Save it to open it in something else."),
  );
}

function appCard(block: Extract<Block, { type: "app" }>, ref: BlockRef, context: CardContext): HTMLElement {
  return el(
    "figure",
    { class: "app", label: `App from ${block.server}` },
    el(
      "figcaption",
      {},
      el("span", { class: "about" }, el("span", { class: "name" }, nameOf(block)), el("span", {}, `App from ${block.server}`)),
      el("span", { class: "actions" }, el("button", { onclick: () => open(block, ref, context.send), label: `Open ${nameOf(block)}` }, "Open")),
    ),
    context.frames.create(block, ref),
  );
}

function open(block: Block, ref: BlockRef, send: Send) {
  if (block.type === "resource_link") {
    const to = target(block.uri);
    if (to && "url" in to) return send({ call: "openLink", url: to.url });
    if (to) return send({ call: "openPanel", name: "file", detail: to.path });
  }
  send({ call: "openPanel", name: "attachment", detail: `${ref.seq}/${ref.index}` });
}

function drawPreview(block: Block, ref: BlockRef, context: CardContext): Node | null {
  switch (block.type) {
    case "image": {
      const image = el("img");
      const box = el("div", { class: "preview picture arriving" }, image);
      image.alt = block.name ?? "";
      image.decoding = "async";
      // A long thread can have hundreds, and you see two.
      image.loading = "lazy";
      image.onload = () => box.classList.remove("arriving");
      image.onerror = () => box.replaceWith(el("div", { class: "preview" }, el("p", { class: "still" }, NOT_LOADED)));
      image.src = address(block.mime, block.data);
      return box;
    }
    case "audio": {
      const audio = el("audio");
      audio.controls = true;
      audio.preload = "metadata";
      audio.src = address(block.mime, block.data);
      return el("div", { class: "preview" }, audio);
    }
    case "resource_link":
      return null;
    case "resource":
      if (/^image\//.test(block.mime)) return drawPreview({ ...block, type: "image" }, ref, context);
      if (/^text\/html|^application\/xhtml/.test(block.mime)) return context.frames.create(block, ref);
      if (!isText(block)) return null;
      return later(block.data, (text) => drawText(text, block.mime, block.uri, context.send));
    case "structured":
      return el("div", { class: "preview" }, drawValue(block.value));
    case "text": {
      const view = new MarkdownView(context.send);
      view.update(block.text);
      return el("div", { class: "preview prose" }, view.el);
    }
    case "app":
      return null;
  }
}

const NOT_LOADED = "It couldn't be loaded. The computer it's on may be offline.";

/** Shows text now if it came with the event, or fetches it once from the host if not (TC5). */
function later(data: Data, draw: (text: string) => Node): HTMLElement {
  const box = el("div", { class: "preview" });
  if ("text" in data) box.append(draw(data.text));
  else if ("base64" in data) box.append(draw(decode(data.base64)));
  else {
    box.append(el("p", { class: "still" }, "Loading."));
    fetch(blobUrl(data.blob.id))
      .then((response) => (response.ok ? response.text() : Promise.reject(new Error(String(response.status)))))
      .then(
        (text) => box.replaceChildren(draw(text)),
        () => box.replaceChildren(el("p", { class: "still" }, NOT_LOADED)),
      );
  }
  return box;
}

function decode(base64: string): string {
  try {
    return new TextDecoder().decode(Uint8Array.from(atob(base64), (char) => char.charCodeAt(0)));
  } catch {
    return "";
  }
}

const blobUrl = (id: string) => `/blob/${encodeURIComponent(id)}`;

/** An address for `src`. An SVG is only ever an image here, and images can't run scripts. */
export function address(mime: string, data: Data): string {
  if ("blob" in data) return blobUrl(data.blob.id);
  const type = /^[\w.+-]+\/[\w.+-]+$/.test(mime) ? mime : "application/octet-stream";
  return "base64" in data
    ? `data:${type};base64,${data.base64}`
    : `data:${type};charset=utf-8,${encodeURIComponent(data.text)}`;
}

function isText(block: Extract<Block, { type: "resource" }>): boolean {
  if ("text" in block.data || ("blob" in block.data && block.data.blob.text)) return true;
  return /^text\/|[/+](?:json|xml|yaml|toml|javascript|typescript|x-sh)\b/.test(block.mime);
}

function drawText(text: string, mime: string, uri: string, send: Send): Node {
  if (/markdown/.test(mime) || /\.mdx?$/i.test(uri)) {
    const view = new MarkdownView(send);
    view.update(text);
    return el("div", { class: "prose" }, view.el);
  }
  if (/csv|tab-separated/.test(mime)) return drawRows(readRows(text, /tab-sep/.test(mime) ? "\t" : ","));
  if (/diff|patch/.test(mime) || /\.(?:diff|patch)$/i.test(uri)) return diff(cut(text));
  if (/[/+]json\b/.test(mime)) {
    try {
      const value: unknown = JSON.parse(text);
      const chart = /\.chart\+/.test(mime) ? readChart(value) : null;
      return chart ? drawChart(chart) : drawValue(value);
    } catch {
      // Not JSON after all, so show what it is.
    }
  }
  return el("pre", { class: "code" }, cut(text));
}

/** A table if it's a list of flat records, and JSON otherwise. */
export function drawValue(value: unknown): HTMLElement {
  const rows = asRows(value);
  return rows ? drawRows(rows) : el("pre", { class: "code" }, cut(JSON.stringify(value, null, 2) ?? "null"));
}

function asRows(value: unknown): string[][] | null {
  if (!Array.isArray(value) || value.length === 0) return null;
  const flat = (record: unknown) =>
    typeof record === "object" && record !== null && !Array.isArray(record) &&
    Object.values(record).every((cell) => typeof cell !== "object" || cell === null);
  if (!value.every(flat)) return null;
  const heads = [...new Set(value.slice(0, 50).flatMap((record) => Object.keys(record as object)))];
  if (heads.length === 0 || heads.length > 12) return null;
  return [heads, ...value.map((record) => heads.map((head) => String((record as Record<string, unknown>)[head] ?? "")))];
}

/** Rows of a CSV file, with "quoted, cells" and "doubled "" quotes". */
export function readRows(text: string, separator: string): string[][] {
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

function drawRows(rows: string[][]): HTMLElement {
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

function cut(text: string): string {
  const lines = text.split("\n", most.lines + 1);
  return lines.length > most.lines ? `${lines.slice(0, most.lines).join("\n")}\n…` : text;
}

function nameOf(block: Block): string {
  switch (block.type) {
    case "image":
      return block.name ?? "Image";
    case "audio":
      return "Audio";
    case "resource_link":
      return block.name || lastPart(block.uri);
    case "resource":
      return lastPart(block.uri);
    case "app":
      return lastPart(block.uri).replace(/\.html?$/i, "").replace(/[-_]+/g, " ").replace(/^./, (c) => c.toUpperCase());
    case "structured":
      return "Data";
    case "text":
      return "Text";
  }
}

const lastPart = (uri: string) => {
  const part = uri.split(/[?#]/)[0]!.replace(/\/+$/, "").split("/").pop() || uri;
  try {
    return decodeURIComponent(part);
  } catch {
    return part;
  }
};
