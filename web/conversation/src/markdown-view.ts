import type { Call } from "./bridge.ts";
import { type IconName, el, grows, icon, iconButton, name, patch, patchInto, setIcon } from "./dom.ts";
import { type Inline, type Md, type Options, type Target, inline, parse } from "./markdown.ts";
import { open as opens } from "./motion.ts";
import { whose } from "./place.ts";

export type Send = (call: Call) => void;

const COPIED_MS = 1500;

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

  constructor(send: Send, options: Options = {}, folds: Folds = { key: "", opened: new Set(), keep: (_, change) => change() }) {
    this.#send = send;
    this.#options = options;
    this.#folds = folds;
  }

  update(text: string, live = false) {
    if (text.includes("\r")) text = text.replace(/\r\n?/g, "\n");
    if (!text.startsWith(this.#text.slice(0, this.#settled.at))) this.#settled = { at: 0, blocks: 0 };
    this.#text = text;
    const { at, blocks: first } = this.#settled;
    const rest = text.slice(at);
    const all = parse(rest, this.#options);
    const blocks = live ? all.slice(0, -1) : all;
    blocks.forEach((block, i) => {
      if (this.#raw[first + i] === block.raw) return;
      this.#raw[first + i] = block.raw;
      const node = drawBlock(block, this.#send, within(this.#folds, first + i));
      const old = this.el.children[first + i];
      if (!old) this.el.append(node);
      else if (!patchInto(old, node)) old.replaceWith(node);
    });
    this.#raw.length = first + blocks.length;
    while (this.el.children.length > this.#raw.length) this.el.lastElementChild!.remove();
    const going = all.at(-1);
    if (going && live) this.#settled = { at: at + offset(rest, going.line), blocks: first + blocks.length };
  }
}

function offset(text: string, line: number): number {
  let at = 0;
  for (; line > 0; line--) at = text.indexOf("\n", at) + 1;
  return at;
}

const within = (folds: Folds, at: number | string): Folds => ({ ...folds, key: `${folds.key} ${at}` });

const drawBlocks = (blocks: Md[], send: Send, folds: Folds) => blocks.map((block, i) => drawBlock(block, send, within(folds, i)));

function drawBlock(block: Md, send: Send, folds: Folds): HTMLElement {
  switch (block.is) {
    case "p":
      return el("p", {}, ...drawInline(block.of, send));
    case "heading":
      return el(`h${Math.min(block.level + 1, 6)}` as "h2", {}, ...drawInline(block.of, send));
    case "code":
      return codeBlock(block.text, block.lang, send);
    case "quote":
      return el("blockquote", {}, ...drawBlocks(block.of, send, folds));
    case "fold":
      return fold(drawInline(block.head, send), drawBlocks(block.of, send, folds), block.open, folds);
    case "rule":
      return el("hr");
    case "list": {
      const list = block.start === null ? el("ul") : el("ol");
      if (list instanceof HTMLOListElement && block.start !== null) list.start = block.start;
      for (const [i, item] of block.items.entries()) {
        const li = el("li", {}, ...drawBlocks(item.of, send, within(folds, i)));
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
            const node = el(tag, {}, ...drawInline(cell, send));
            node.style.textAlign = block.align[i] ?? "";
            return node;
          }),
        );
      const table = el("table", {}, el("thead", {}, row("th", block.head)));
      table.append(el("tbody", {}, ...block.rows.map((cells) => row("td", cells))));
      return el("div", { class: "wide" }, table);
    }
  }
}

const openers = new WeakMap<Element, () => void>();

function fold(head: Node[], inside: Node[], isOpenAtFirst: boolean, { key, opened, keep }: Folds): HTMLElement {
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
  }) }, el("span", {}, ...head), icon("opens"));
  openers.set(body, toggle);
  show();
  return el("div", { class: "details" }, button, body);
}

export function openAround(node: Element) {
  for (let at = node.closest(".details > [hidden]"); at; at = at.closest(".details > [hidden]")) openers.get(at)!();
}

export function drawInline(nodes: Inline[], send: Send): Node[] {
  return nodes.map((node) => {
    switch (node.is) {
      case "text":
        return document.createTextNode(node.text);
      case "code":
        return el("code", {}, node.text);
      case "break":
        return el("br");
      case "link":
        return link(node.to, drawInline(node.of, send), send);
      default:
        return el(node.is, {}, ...drawInline(node.of, send));
    }
  });
}

export function drawSaid(text: string, send: Send): Node[] {
  return drawInline(inline(text), send);
}

function link(to: Target, label: Node[], send: Send): HTMLElement {
  const open = () =>
    send("url" in to ? { call: "openLink", url: to.url } : { call: "openPanel", name: "file", detail: to.path });
  const address = "url" in to ? to.url : to.path;
  const node = el("a", { class: "link", title: address, onclick: open }, ...label);
  node.setAttribute("role", "link");
  node.tabIndex = 0;
  node.addEventListener("keydown", (event) => {
    if (event.key === "Enter") open();
  });
  if (!("url" in to)) return node;
  const shown = node.textContent ?? "";
  const elsewhere = disguised(shown, to.url);
  if (elsewhere) return el("span", {}, node, ` (${elsewhere})`);
  const local = whose(to.url, shown);
  return local ? el("span", {}, node, local) : node;
}

export function disguised(label: string, url: string): string | null {
  const shown = /^\s*(?:https?:\/\/)?((?:[a-z0-9-]+\.)+[a-z]{2,})(?=[/:?#\s]|$)/i.exec(label)?.[1]?.toLowerCase();
  const { hostname } = new URL(url);
  const bare = (host: string) => host.replace(/^www\./, "");
  return shown && hostname && bare(shown) !== bare(hostname) ? hostname : null;
}

const codes = new WeakMap<Element, string>();

export function codeBlock(text: string, lang: string, send: Send): HTMLElement {
  const isDiff = /^(?:diff|patch|udiff)$/.test(lang);
  const pre = isDiff ? diff(text) : el("pre", { class: "code" }, el("code", {}, text));
  pre.tabIndex = 0;
  const box: HTMLElement = el("div", { class: "codebox" }, pre, copyButton(send, () => codes.get(box)!));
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

export function copyButton(send: Send, text: () => string, label = "Copy"): HTMLButtonElement {
  const show = (mark: IconName, says: string) => {
    setIcon(button, mark);
    name(button, says);
  };
  const button = iconButton("copy", label, () => {
    send({ call: "copy", text: text() });
    show("done", "Copied");
    setTimeout(() => show("copy", label), COPIED_MS);
  });
  button.classList.add("copy");
  return button;
}

export function copied(button: HTMLButtonElement, send: Send, call: Call) {
  send(call);
  button.textContent = "Copied";
  setTimeout(() => (button.textContent = "Copy"), COPIED_MS);
}

export function diff(text: string): HTMLPreElement {
  const lines = text.split("\n").map((line) => {
    const file = /^(?:\+\+\+|---|diff |index )/.test(line);
    const kind = file || line.startsWith("@@") ? "at" : line[0] === "+" ? "add" : line[0] === "-" ? "del" : "";
    return el("span", { class: kind }, line || " ");
  });
  return el("pre", { class: "code diff" }, ...lines);
}
