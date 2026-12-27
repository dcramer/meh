import type { Call } from "./proto.ts";
import { type IconName, el, grows, icon, iconButton, name, patch, patchInto, setIcon } from "./dom.ts";
import { type Way, wayOf } from "./direction.ts";
import { disguised } from "./disguised.ts";
import { type Inline, type Md, type Options, type Target, inline, parse } from "./markdown.ts";
import { linesOf } from "./diff.ts";
import { open as opens } from "./motion.ts";
import { offsetOf, settledIn } from "./settled.ts";
import { whose } from "./computer.ts";
import { openLink } from "./links.ts";

export type Send = (call: Call) => void;
export type ResolveFile = (path: string) => (() => void) | null;

const COPIED_MS = 1500;
const DIGITS_IN_INDENT = 2;
const AS_WIDE_AS_TWO = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]/gu;

export interface Folds {
  key: string;
  opened: Set<string>;
  keep(node: Element, change: () => void): void;
}

export class MarkdownView {
  readonly el = el("div", { class: "md" });
  #text = "";
  #raw: string[] = [];
  #settled = { at: 0, blocks: 0 };
  #send: Send;
  #options: Options;
  #folds: Folds;
  #resolveFile?: ResolveFile;

  constructor(
    send: Send,
    options: Options = {},
    folds: Folds = { key: "", opened: new Set(), keep: (_, change) => change() },
    resolveFile?: ResolveFile,
  ) {
    this.#send = send;
    this.#options = options;
    this.#folds = folds;
    this.#resolveFile = resolveFile;
  }

  update(text: string, live = false) {
    if (text.includes("\r")) text = text.replace(/\r\n?/g, "\n");
    if (!text.startsWith(this.#text.slice(0, this.#settled.at))) this.#settled = { at: 0, blocks: 0 };
    this.#text = text;
    const { at, blocks: first } = this.#settled;
    const rest = text.slice(at);
    const all = parse(rest, this.#options);
    const blocks = live ? all.slice(0, settledIn(all, rest)) : all;
    blocks.forEach((block, i) => {
      if (this.#raw[first + i] === block.raw) return;
      this.#raw[first + i] = block.raw;
      const node = drawBlock(block, this.#send, within(this.#folds, first + i), "ltr", this.#resolveFile);
      const old = this.el.children[first + i];
      if (!old) this.el.append(node);
      else if (!patchInto(old, node)) old.replaceWith(node);
    });
    this.#raw.length = first + blocks.length;
    while (this.el.children.length > this.#raw.length) this.el.lastElementChild!.remove();
    const going = all[blocks.length];
    if (going && live) this.#settled = { at: at + offsetOf(rest, going.line), blocks: first + blocks.length };
  }
}

const within = (folds: Folds, at: number | string): Folds => ({ ...folds, key: `${folds.key} ${at}` });

const drawBlocks = (blocks: Md[], send: Send, folds: Folds, around: Way, resolveFile?: ResolveFile) =>
  blocks.map((block, i) => drawBlock(block, send, within(folds, i), around, resolveFile));

function drawBlock(block: Md, send: Send, folds: Folds, around: Way = "ltr", resolveFile?: ResolveFile): HTMLElement {
  const way = wayOf(block) ?? around;
  return turned(drawTurned(block, send, folds, way, resolveFile), way, around);
}

function turned<E extends HTMLElement>(node: E, way: Way, around: Way): E {
  if (way !== around) node.dir = way;
  return node;
}

function drawTurned(block: Md, send: Send, folds: Folds, way: Way, resolveFile?: ResolveFile): HTMLElement {
  switch (block.is) {
    case "p":
      return el("p", {}, ...drawInline(block.of, send, resolveFile));
    case "heading":
      return el(`h${Math.min(block.level + 1, 6)}` as "h2", {}, ...drawInline(block.of, send, resolveFile));
    case "code":
      return codeBlock(block.text, block.lang, send);
    case "quote":
      return el("blockquote", {}, ...drawBlocks(block.of, send, folds, way, resolveFile));
    case "fold":
      return fold(turned(el("span", {}, ...drawInline(block.head, send, resolveFile)), wayOf(block.head) ?? way, way), drawBlocks(block.of, send, folds, way, resolveFile), block.open, folds);
    case "rule":
      return el("hr");
    case "list": {
      const list = block.start === null ? el("ul") : el("ol");
      if (list instanceof HTMLOListElement && block.start !== null) {
        list.start = block.start;
        const digits = String(block.start + block.items.length - 1).length;
        if (digits > DIGITS_IN_INDENT) list.style.paddingInlineStart = `calc(var(--indent) + ${digits - DIGITS_IN_INDENT}ch)`;
      }
      for (const [i, item] of block.items.entries()) {
        const li = el("li", {}, ...drawBlocks(item.of, send, within(folds, i), way, resolveFile));
        if (item.done !== null) {
          const mark = el("span", { class: "mark", label: item.done ? "Done" : "Not done" }, icon(item.done ? "done" : "pending"));
          mark.setAttribute("role", "img");
          li.className = "task";
          li.prepend(mark);
        }
        list.append(li);
      }
      return list;
    }
    case "table": {
      const row = (tag: "th" | "td", cells: Inline[][]) =>
        el(
          "tr",
          {},
          ...cells.map((cell, i) => {
            const node = turned(el(tag, {}, ...drawInline(cell, send, resolveFile)), wayOf(cell) ?? way, way);
            node.style.textAlign = block.align[i] ?? "";
            return node;
          }),
        );
      const table = el("table", {}, el("thead", {}, row("th", block.head)));
      const columns = block.head.map((_, i) => [block.head, ...block.rows].map((cells) => lettersOf(cells[i]!)));
      table.style.setProperty("--columns", String(columns.length));
      table.style.setProperty("--longest-words", String(columns.reduce((all, cells) => all + Math.max(...cells.map(longestWord)), 0)));
      table.querySelectorAll("th").forEach((th, i) => th.style.setProperty("--letters", String(Math.max(...columns[i]!.map((cell) => cell.replace(AS_WIDE_AS_TWO, "xx").length)))));
      table.append(el("tbody", {}, ...block.rows.map((cells) => row("td", cells))));
      return el("div", { class: "wide" }, table);
    }
  }
}

const lettersOf = (nodes: Inline[]): string => nodes.map((node) => ("text" in node ? node.text : "of" in node ? lettersOf(node.of) : "\n")).join("");
const longestWord = (text: string) => Math.max(...text.replace(AS_WIDE_AS_TWO, " xx ").split(/[\s-]/).map((word) => word.length));

const openers = new WeakMap<Element, () => void>();

function fold(head: HTMLElement, inside: Node[], isOpenAtFirst: boolean, { key, opened, keep }: Folds): HTMLElement {
  const changed = `fold ${key}`;
  const body = el("div", { class: "md" }, ...inside);
  const show = () => {
    body.hidden = opened.has(changed) === isOpenAtFirst;
    button.setAttribute("aria-expanded", String(!body.hidden));
  };
  const toggle = () => {
    if (!opened.delete(changed)) opened.add(changed);
    show();
  };
  const button = el("button", { onclick: () => keep(button, () => {
    toggle();
    if (!body.hidden) opens(body);
  }) }, head, icon("opens"));
  openers.set(body, toggle);
  show();
  return el("div", { class: "details" }, button, body);
}

export function openAround(node: Element) {
  for (let at = node.closest(".details > [hidden]"); at; at = at.closest(".details > [hidden]")) openers.get(at)!();
}

export function drawInline(nodes: Inline[], send: Send, resolveFile?: ResolveFile): Node[] {
  return nodes.flatMap((node): Node[] => {
    switch (node.is) {
      case "text":
        return [document.createTextNode(node.text)];
      case "code":
        return [el("code", {}, node.text)];
      case "break":
        return [el("br")];
      case "link": {
        const label = drawInline(node.of, send, resolveFile);
        if (!("url" in node.to) && resolveFile) {
          const open = resolveFile(node.to.path);
          return open ? [drawLink(node.to.path, label, open)] : label;
        }
        return [link(node.to, label, send)];
      }
      default:
        return [el(node.is, {}, ...drawInline(node.of, send, resolveFile))];
    }
  });
}

export function drawSaid(text: string, send: Send, options: Options = {}): Node[] {
  return drawInline(inline(text, options), send);
}

export function drawLink(title: string, label: Node[], open: (event: MouseEvent | KeyboardEvent) => void): HTMLElement {
  const node = el("a", { class: "link", title, onclick: open }, ...label);
  node.setAttribute("role", "link");
  node.tabIndex = 0;
  node.addEventListener("keydown", (event) => {
    if (event.key === "Enter") open(event);
  });
  return node;
}

function link(to: Target, label: Node[], send: Send): HTMLElement {
  if (!("url" in to)) return drawLink(to.path, label, () => send({ call: "openPanel", name: "file", detail: to.path }));
  const node = drawLink(to.url, label, (event) => openLink(to.url, send, event));
  node.dataset.url = to.url;
  const shown = node.textContent ?? "";
  const elsewhere = disguised(shown, to.url);
  if (elsewhere) return el("span", {}, node, ` (${elsewhere})`);
  const local = whose(to.url, shown);
  return local ? el("span", {}, node, local) : node;
}

const codes = new WeakMap<Element, string>();

export function codeBlock(text: string, lang: string, send: Send): HTMLElement {
  const isDiff = /^(?:diff|patch|udiff)$/.test(lang);
  const pre = isDiff ? diff(text) : el("pre", { class: "code" }, el("code", {}, text));
  pre.tabIndex = 0;
  const box: HTMLElement = el("div", { class: "codebox" }, pre, copyButton(() => send({ call: "copy", text: codes.get(box)! })));
  codes.set(box, text);
  return grows(box, (next) => {
    codes.set(box, codes.get(next)!);
    const [from] = next.children;
    if (from!.className === pre.className) patch(pre, [...from!.childNodes]);
    else {
      pre.className = from!.className;
      pre.replaceChildren(...from!.childNodes);
    }
  });
}

export function copyButton(copy: () => void, label = "Copy"): HTMLButtonElement {
  const show = (mark: IconName, says: string) => {
    setIcon(button, mark);
    name(button, says);
  };
  const button = iconButton("copy", label, () => {
    copy();
    show("done", "Copied");
    setTimeout(() => show("copy", label), COPIED_MS);
  });
  button.classList.add("copy");
  return button;
}

export function diff(text: string): HTMLPreElement {
  return el(
    "pre",
    { class: "code diff" },
    ...linesOf(text).map((line) => {
      if (!line.changed?.length) return el("span", { class: line.is }, line.text || " ");
      const parts: (string | HTMLElement)[] = [];
      let cursor = 0;
      for (const [start, end] of line.changed) {
        if (start > cursor) parts.push(line.text.slice(cursor, start));
        parts.push(el("mark", { class: "word" }, line.text.slice(start, end)));
        cursor = end;
      }
      if (cursor < line.text.length) parts.push(line.text.slice(cursor));
      return el("span", { class: line.is }, ...parts);
    }),
  );
}
