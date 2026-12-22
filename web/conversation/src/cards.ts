import type { AppFrames, Shows } from "./app-frame.ts";
import { drawChart, readChart } from "./chart.ts";
import { type IconName, el, icon, iconButton } from "./dom.ts";
import { whenIdle } from "./idle.ts";
import { type ShownModel, type ShownPage, isModel, isPage } from "./items.ts";
import { target } from "./markdown.ts";
import { blobUrl, bring, drawCleared, drawNotNow, isCleared, look, redraw } from "./missing.ts";
import { MarkdownView, type Send, copyButton, diff } from "./markdown-view.ts";
import type { Block, BlockRef, Data } from "./proto.ts";

const PREVIEW = { lines: 200, rows: 50 };
const WHOLE = { lines: 50_000, rows: 5_000 };
const DRAWN_AT_ONCE = 20_000;
let most = PREVIEW;

export interface Panel {
  readonly hasPanel: boolean;
  openWhole(block: Block, ref: BlockRef): void;
}

export interface CardContext extends Panel {
  send: Send;
  frames: AppFrames;
  keep(node: Element, change: () => void): void;
}

type Draws = Pick<CardContext, "send" | "frames">;

export function drawCard(block: Block, ref: BlockRef, by: Node[], context: CardContext, openItself?: () => void): HTMLElement {
  if (block.type === "app") return appCard(block, ref, context);
  const { send } = context;
  const name = nameOf(block);
  const about = el("span", { class: "about" }, el("span", { class: "name" }, name), by.length > 0 && el("span", { class: "by" }, ...by));
  const opens: Opens | null = openItself ? (context.hasPanel ? { icon: "opens", act: openItself } : null) : canOpen(block, context) ? openingOf(block, ref, context) : null;
  if (block.type === "resource_link" && opens) return cardThatOpens(opens, about);
  if (isGone(block)) return clearedCard(block);
  const more = el("button", { class: "link", hidden: true, onclick: () => context.keep(card, () => context.frames.unfold(ref)) });
  const preview = drawPreview(block, ref, context, { name, more, cleared: () => card.replaceWith(clearedCard(block)) });

  const actions: HTMLButtonElement[] = isPage(block) ? [more] : [];
  if (opens) actions.push(iconButton(opens.icon, `Open ${name}`, opens.act));
  if (block.type !== "resource_link") {
    if (canCopy(block)) actions.push(copyButton(() => send({ call: "copyBlock", block: ref }), `Copy ${name}`));
    actions.push(iconButton("save", `Save ${name}`, () => send({ call: "saveBlock", block: ref })));
  }

  const card = el(
    "figure",
    { class: `card ${block.type}`, label: name },
    preview,
    el(
      "figcaption",
      {},
      about,
      el("span", { class: "actions" }, ...actions),
    ),
  );
  return card;
}

const filesOf = (block: Block): Data[] => (block.type === "app" ? [block.html, ...(block.given ? [block.given] : [])] : "data" in block ? [block.data] : []);

function isGone(block: Block): boolean {
  return filesOf(block).some((data) => "blob" in data && isCleared(blobUrl(data)));
}

const isImage = (block: Block) => block.type === "image" || (block.type === "resource" && /^image\//.test(block.mime));
const clearedCard = (block: Block) => drawCleared(nameOf(block), isImage(block) ? "noPicture" : "noFile");

type Opens = { icon: IconName; act: () => void };

export function cardThatOpens({ icon: shows, act }: Opens, ...what: Node[]): HTMLButtonElement {
  return el("button", { class: "card-button", onclick: act }, ...what, icon(shows));
}

export type InFrame = ShownPage | ShownModel | Extract<Block, { type: "app" }>;

export const isInFrame = (block: Block): block is InFrame => block.type === "app" || isPage(block) || isModel(block);

export function drawWholePage(block: InFrame, ref: BlockRef, { frames }: Draws): HTMLElement {
  const cleared = () => all.replaceChildren(el("div", { class: "still" }, clearedCard(block)));
  const all = el("div", { class: "whole", label: nameOf(block) }, frames.create(block, ref, { name: nameOf(block), isWhole: true, cleared }));
  return all;
}

export function drawWhole(block: Block, ref: BlockRef, context: Draws): HTMLElement {
  if (isInFrame(block)) return drawWholePage(block, ref, context);
  most = WHOLE;
  const cleared = () => all.replaceChildren(el("div", { class: "still" }, clearedCard(block)));
  const drawn = drawPreview(block, ref, context, { name: nameOf(block), cleared });
  const all = el(
    "div",
    { class: "whole", label: nameOf(block) },
    drawn ?? el("p", { class: "still" }, "meh can't show this kind of file. Save it and open it in something else."),
  );
  return all;
}

function appCard(block: Extract<Block, { type: "app" }>, ref: BlockRef, context: CardContext): HTMLElement {
  if (isGone(block)) return clearedCard(block);
  const card = el(
    "figure",
    { class: "app", label: `App from ${block.server}` },
    el(
      "figcaption",
      {},
      el("span", { class: "about" }, el("span", { class: "name" }, nameOf(block)), el("span", {}, `App from ${block.server}`)),
      canOpen(block, context) && el("span", { class: "actions" }, openButton(block, ref, context)),
    ),
    context.frames.create(block, ref, { name: nameOf(block), cleared: () => card.replaceWith(clearedCard(block)) }),
  );
  return card;
}

function canOpen(block: Block, context: CardContext): boolean {
  if (context.hasPanel || isInFrame(block)) return true;
  return leadsTo(block) !== null;
}

const leadsTo = (block: Block) => (block.type === "resource_link" ? target(block.uri) : null);

function openButton(block: Block, ref: BlockRef, context: CardContext): HTMLButtonElement {
  const { icon, act } = openingOf(block, ref, context);
  return iconButton(icon, `Open ${nameOf(block)}`, act);
}

export const openingIcon = ({ hasPanel }: Panel): IconName => (hasPanel ? "panel" : "expand");

function openingOf(block: Block, ref: BlockRef, context: CardContext): Opens {
  const { send, openWhole } = context;
  const to = leadsTo(block);
  if (to && "url" in to) return { icon: "outside", act: () => send({ call: "openLink", url: to.url }) };
  if (to) return { icon: "opens", act: () => send({ call: "openPanel", name: "file", detail: to.path }) };
  return { icon: block.type === "resource_link" ? "opens" : openingIcon(context), act: () => openWhole(block, ref) };
}

function drawPreview(block: Block, ref: BlockRef, context: Draws, shows: Shows): Node | null {
  switch (block.type) {
    case "image": {
      const image = el("img");
      const box = el("div", { class: "preview picture" }, image);
      image.alt = block.name ?? "";
      image.decoding = "async";
      const from = address(block.mime, block.data);
      const load = () => {
        box.replaceChildren(image);
        image.src = from;
      };
      image.onerror = () => void look(from, (found) => (found === "cleared" ? shows.cleared() : box.replaceChildren(el("p", { class: "still" }, ...drawNotNow(load)))));
      load();
      return box;
    }
    case "audio": {
      const audio = el("audio");
      audio.controls = true;
      audio.preload = "metadata";
      const from = address(block.mime, block.data);
      audio.onerror = () => void look(from, (found) => found === "cleared" && shows.cleared());
      audio.src = from;
      return el("div", { class: "preview" }, audio);
    }
    case "resource_link":
      return null;
    case "resource":
      if (/^image\//.test(block.mime)) return drawPreview({ ...block, type: "image" }, ref, context, shows);
      if (isInFrame(block)) return context.frames.create(block, ref, shows);
      if (!isText(block)) return null;
      return later(block.data, (text) => drawText(text, block.mime, block.uri, context.send), shows.cleared);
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

function later(data: Data, draw: (text: string) => Node, cleared: () => void): HTMLElement {
  const box = el("div", { class: "preview" });
  const drawNow = (text: string) => box.replaceChildren(draw(text));
  const loading = () => box.replaceChildren(el("p", { class: "still" }, "Loading."));
  if (!("blob" in data)) {
    const text = "text" in data ? data.text : decode(data.base64);
    if (text.length < DRAWN_AT_ONCE) drawNow(text);
    else {
      loading();
      whenIdle(() => drawNow(text));
    }
  } else {
    const from = blobUrl(data);
    const load = async () => {
      loading();
      const text = await (await bring(from))?.text().catch(() => null);
      if (typeof text === "string") whenIdle(() => drawNow(text));
      else if (isCleared(from)) redraw(cleared);
      else box.replaceChildren(el("p", { class: "still" }, ...drawNotNow(() => void load())));
    };
    void load();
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

export function address(mime: string, data: Data): string {
  if ("blob" in data) return blobUrl(data);
  const type = /^[\w.+-]+\/[\w.+-]+$/.test(mime) ? mime : "application/octet-stream";
  return "base64" in data
    ? `data:${type};base64,${data.base64}`
    : `data:${type};charset=utf-8,${encodeURIComponent(data.text)}`;
}

function canCopy(block: Block): boolean {
  return block.type !== "audio" && (block.type !== "resource" || /^image\//.test(block.mime) || isText(block));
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
    }
  }
  return el("pre", { class: "code" }, cut(text));
}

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

export function cut(text: string): string {
  const lines = text.split("\n", most.lines + 1);
  return lines.length > most.lines ? `${lines.slice(0, most.lines).join("\n")}\n…` : text;
}

export function nameOf(block: Block): string {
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
