import type { Call } from "./proto.ts";
import { type IconName, el, grows, icon, iconButton, isNewTab, name, patch, patchInto, setIcon } from "./dom.ts";
import { type Way, wayOf } from "./bidi.ts";
import { disguised } from "./link-spoof.ts";
import { type Inline, type Md, type Options, type Target, inline, parse } from "./markdown.ts";
import { linesOf } from "./diff.ts";
import { highlightCode } from "./syntax.ts";
import { open as opens } from "./motion.ts";
import { offsetOf, settledIn } from "./stable-blocks.ts";
import { whose } from "./remote-host.ts";
import { openLink, showThreadTitle } from "./links.ts";
import type { MermaidSurface } from "./mermaid/signature.ts";
import { type MermaidContext, mermaidBlock } from "./mermaid/view.ts";

export type Send = (call: Call) => void;
export type ResolveFile = (path: string) => (() => void) | null;

const COPIED_MS = 1500;
const DIGITS_IN_INDENT = 1;
const SHORT_CODE_CHARS = 22;
const FOLD_CODE_LINES = 35;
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
  #mermaid?: MermaidContext;

  constructor(
    send: Send,
    options: Options = {},
    folds: Folds = { key: "", opened: new Set(), keep: (_, change) => change() },
    resolveFile?: ResolveFile,
    mermaid?: MermaidContext,
  ) {
    this.#send = send;
    this.#options = { ...options, linkCodePaths: options.linkCodePaths ?? (!options.plain && options.linkFiles !== false) };
    this.#folds = folds;
    this.#resolveFile = resolveFile;
    this.#mermaid = mermaid;
  }

  update(text: string, live = false) {
    if (text.includes("\r")) text = text.replace(/\r\n?/g, "\n");
    if (!text.startsWith(this.#text.slice(0, this.#settled.at))) this.#settled = { at: 0, blocks: 0 };
    this.#text = text;
    const { at, blocks: first } = this.#settled;
    const rest = text.slice(at);
    const all = parse(rest, this.#options);
    const blocks = live ? all.slice(0, settledIn(all, rest)) : all;
    const lineOffset = at > 0 ? lineCountOf(text.slice(0, at)) - 1 : 0;
    blocks.forEach((block, i) => {
      if (this.#raw[first + i] === block.raw) return;
      this.#raw[first + i] = block.raw;
      const node = drawBlock(block, this.#send, within(this.#folds, first + i), "ltr", this.#resolveFile, this.#mermaid, this.#options.plain ? "raise_3" : this.#options.surface);
      if (this.#options.sourceLines) node.dataset.line = String(lineOffset + block.line + 1);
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

const drawBlocks = (blocks: Md[], send: Send, folds: Folds, around: Way, resolveFile?: ResolveFile, mermaid?: MermaidContext, surface?: MermaidSurface) =>
  blocks.map((block, i) => drawBlock(block, send, within(folds, i), around, resolveFile, mermaid, surface));

function drawBlock(block: Md, send: Send, folds: Folds, around: Way = "ltr", resolveFile?: ResolveFile, mermaid?: MermaidContext, surface?: MermaidSurface): HTMLElement {
  const way = wayOf(block) ?? around;
  return turned(drawTurned(block, send, folds, way, resolveFile, mermaid, surface), way, around);
}

function turned<E extends HTMLElement>(node: E, way: Way, around: Way): E {
  if (way !== around) node.dir = way;
  return node;
}

function drawTurned(block: Md, send: Send, folds: Folds, way: Way, resolveFile?: ResolveFile, mermaid?: MermaidContext, surface?: MermaidSurface): HTMLElement {
  switch (block.is) {
    case "p":
      return el("p", {}, ...drawInline(block.of, send, resolveFile));
    case "heading":
      return el(`h${Math.min(block.level + 1, 6)}` as "h2", {}, ...drawInline(block.of, send, resolveFile));
    case "code":
      if (mermaid && block.closed && block.lang.toLowerCase() === "mermaid" && block.text.trim()) {
        return mermaidBlock(block.text, send, { title: block.title, folds, context: mermaid, surface });
      }
      return codeBlock(block.text, block.lang, send, block.title, folds);
    case "quote":
      return el("blockquote", {}, ...drawBlocks(block.of, send, folds, way, resolveFile, mermaid, surface));
    case "fold":
      return fold(turned(el("span", {}, ...drawInline(block.head, send, resolveFile)), wayOf(block.head) ?? way, way), drawBlocks(block.of, send, folds, way, resolveFile, mermaid, surface), block.open, folds);
    case "rule":
      return el("hr");
    case "list": {
      const list = block.start === null ? el("ul") : el("ol");
      if (list instanceof HTMLOListElement && block.start !== null) {
        list.start = block.start;
        const digits = String(block.start + block.items.length - 1).length;
        if (digits > DIGITS_IN_INDENT) list.style.paddingInlineStart = `calc(var(--indent) + ${(digits - DIGITS_IN_INDENT) * 0.7}ch)`;
      }
      for (const [i, item] of block.items.entries()) {
        const li = el("li", {}, ...drawBlocks(item.of, send, within(folds, i), way, resolveFile, mermaid, surface));
        if (item.done !== null) {
          const mark = el("span", { class: "mark", label: item.done ? "Done" : "Not done" }, icon(item.done ? "done" : "pending"));
          mark.setAttribute("role", "img");
          li.className = item.done ? "task is-done" : "task";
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
      const wide = el("div", { class: "wide" }, table);
      wide.addEventListener("scroll", () => syncTableOverflow(wide), { passive: true });
      tableOverflow?.observe(wide);
      const scroll = el("div", { class: "table-scroll" }, wide);
      const copy = copyButton(() => send({ call: "copy", text: tables.get(box)! }), "Copy table");
      const box: HTMLElement = el("div", { class: "tablebox" }, scroll, copy);
      tables.set(box, block.raw);
      return grows(box, (next) => {
        tables.set(box, tables.get(next)!);
        const nextTable = next.querySelector("table")!;
        table.style.setProperty("--columns", nextTable.style.getPropertyValue("--columns"));
        table.style.setProperty("--longest-words", nextTable.style.getPropertyValue("--longest-words"));
        patch(table, [...nextTable.childNodes]);
        syncTableOverflow(wide);
      });
    }
  }
}

const lettersOf = (nodes: Inline[]): string => nodes.map((node) => ("text" in node ? node.text : "of" in node ? lettersOf(node.of) : "\n")).join("");
const longestWord = (text: string) => Math.max(...text.replace(AS_WIDE_AS_TWO, " xx ").split(/[\s-]/).map((word) => word.length));

const openers = new WeakMap<Element, () => void>();

export const onOpenAround = (folded: Element, open: () => void) => void openers.set(folded, open);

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
  openers.set(body, () => {
    if (body.hidden) toggle();
  });
  show();
  return el("div", { class: "details" }, button, body);
}

export function openAround(node: Element) {
  for (let at: Element | null = node; at; at = at.parentElement) openers.get(at)?.();
}

export function drawInline(nodes: Inline[], send: Send, resolveFile?: ResolveFile): Node[] {
  return nodes.flatMap((node): Node[] => {
    switch (node.is) {
      case "text":
        return [document.createTextNode(node.text)];
      case "code": {
        const isShort = node.text.length <= SHORT_CODE_CHARS && !/\s/.test(node.text);
        return [el("code", isShort ? { class: "nowrap" } : {}, node.text)];
      }
      case "break":
        return [el("br")];
      case "link": {
        const label = drawInline(node.of, send, resolveFile);
        if ("path" in node.to && resolveFile) {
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
  if ("thread" in to) {
    const node = drawLink("Open this thread", label, () => send({ call: "openPanel", name: "thread", detail: to.thread }));
    const address = `meh://thread/${to.thread}`;
    node.dataset.url = address;
    if (node.textContent.startsWith(address)) showThreadTitle(node, to.thread);
    return node;
  }
  if ("path" in to) {
    return drawLink(to.path, label, (event) => {
      const inTab = isNewTab(event);
      send({ call: "openPanel", name: "file", detail: to.path, ...(inTab && { inTab: true }) });
    });
  }
  const node = drawLink(to.url, label, (event) => openLink(to.url, send, event));
  node.dataset.url = to.url;
  const shown = node.textContent;
  const elsewhere = disguised(shown, to.url);
  if (elsewhere) return el("span", {}, node, ` (${elsewhere})`);
  const local = whose(node, to.url);
  return local ? el("span", {}, node, local) : node;
}

const codes = new WeakMap<Element, string>();
const tables = new WeakMap<Element, string>();

const codeOverflow = typeof ResizeObserver === "function"
  ? new ResizeObserver((entries) => {
      for (const { target } of entries) syncOverflow(target as HTMLElement);
    })
  : null;

const tableOverflow = typeof ResizeObserver === "function"
  ? new ResizeObserver((entries) => {
      for (const { target } of entries) syncTableOverflow(target as HTMLElement);
    })
  : null;

function syncOverflow(pre: HTMLElement) {
  const scroll = pre.parentElement;
  if (!scroll) return;
  const hasMore = !pre.classList.contains("is-wrapped") && pre.scrollWidth - pre.clientWidth - pre.scrollLeft > 2;
  scroll.classList.toggle("has-overflow", hasMore);
}

function syncTableOverflow(wide: HTMLElement) {
  const scroll = wide.parentElement;
  if (!scroll) return;
  const max = wide.scrollWidth - wide.clientWidth;
  const hasMore = max > 2 && max - Math.abs(wide.scrollLeft) > 2;
  scroll.classList.toggle("has-overflow", hasMore);
}

function drawCodeContent(text: string, lang: string): HTMLElement {
  const highlighted = highlightCode(text, lang);
  return highlighted ? el("code", {}, ...highlighted) : el("code", {}, text);
}

function drawCodeTitle(lang: string, title?: string): HTMLElement {
  if (lang && title) {
    return el("span", { class: "code-title" }, el("span", { class: "code-file", title }, title), el("span", { class: "code-lang" }, lang));
  }
  if (title) return el("span", { class: "code-title" }, el("span", { class: "code-file", title }, title));
  return el("span", { class: "code-lang" }, lang);
}

const lineCountOf = (text: string) => {
  if (!text) return 0;
  let count = 1;
  for (let i = 0; i < text.length; i++) if (text.charCodeAt(i) === 10) count++;
  return count;
};

export interface Preview {
  acts: HTMLElement[];
  changed(text: string, title?: string): void;
  showCode(): void;
}

export function codeBlock(text: string, lang: string, send: Send, title?: string, folds?: Folds, preview?: Preview): HTMLElement {
  const isDiff = /^(?:diff|patch|udiff)$/.test(lang);
  const hasHead = !!preview || ((!!lang || !!title) && (text.includes("\n") || !!title));
  const pre = isDiff ? diff(text) : el("pre", { class: "code" }, drawCodeContent(text, lang));
  pre.tabIndex = 0;
  pre.addEventListener("scroll", () => syncOverflow(pre), { passive: true });
  codeOverflow?.observe(pre);
  const scroll = el("div", { class: "code-scroll" }, pre);
  const copy = copyButton(() => send({ call: "copy", text: codes.get(box)! }));
  let head: HTMLElement | null = null;
  if (hasHead) {
    const wrap = el("button", {
      class: "code-wrap",
      onclick: () => {
        const wrapped = pre.classList.toggle("is-wrapped");
        wrap.setAttribute("aria-pressed", String(wrapped));
        syncOverflow(pre);
      },
    }, "Wrap");
    wrap.setAttribute("aria-pressed", "false");
    head = el("div", { class: "code-head" }, drawCodeTitle(lang, title), el("span", { class: "code-acts" }, ...(preview?.acts ?? []), wrap, copy));
  }
  const foldKey = folds ? `code ${folds.key}` : "";
  const foldButton = el("button", { class: "card-fold", hidden: true });
  const syncFold = (lines: number) => {
    const canFold = !!folds && lines > FOLD_CODE_LINES;
    const isFolded = canFold && !folds!.opened.has(foldKey);
    scroll.classList.toggle("is-folded", isFolded);
    foldButton.hidden = !canFold;
    if (canFold) {
      foldButton.textContent = isFolded ? `Show all ${lines} lines` : "Show less";
      foldButton.setAttribute("aria-expanded", String(!isFolded));
    }
  };
  const toggleFold = () => {
    if (!folds) return;
    if (!folds.opened.delete(foldKey)) folds.opened.add(foldKey);
    syncFold(lineCountOf(codes.get(box)!));
  };
  openers.set(scroll, () => {
    preview?.showCode();
    if (scroll.classList.contains("is-folded")) toggleFold();
  });
  foldButton.onclick = () => {
    if (!folds) return;
    folds.keep(scroll.matches(".is-folded") ? scroll : foldButton, toggleFold);
  };
  const box: HTMLElement = el("div", { class: hasHead ? "codebox has-head" : "codebox" }, head, scroll, foldButton, !hasHead && copy);
  codes.set(box, text);
  syncFold(lineCountOf(text));
  return grows(box, (next) => {
    const nextText = codes.get(next)!;
    codes.set(box, nextText);
    const curHead = box.querySelector(".code-head");
    const nextHead = next.querySelector(".code-head");
    if (curHead && nextHead) {
      const curTitle = curHead.firstElementChild;
      const nextTitle = nextHead.firstElementChild;
      if (curTitle && nextTitle && curTitle.outerHTML !== nextTitle.outerHTML) curTitle.replaceWith(nextTitle);
    }
    const from = next.querySelector("pre")!;
    const wrapped = pre.classList.contains("is-wrapped");
    if (from.className === pre.className.replace(" is-wrapped", "")) patch(pre, [...from.childNodes]);
    else {
      pre.className = wrapped ? `${from.className} is-wrapped` : from.className;
      pre.replaceChildren(...from.childNodes);
    }
    syncFold(lineCountOf(nextText));
    syncOverflow(pre);
    preview?.changed(nextText, next.querySelector(".code-file")?.textContent ?? undefined);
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
    ...linesOf(text).map((line, index) => {
      const span = (() => {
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
      })();
      span.dataset.line = String(index + 1);
      return span;
    }),
  );
}
