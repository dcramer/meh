import type { Call } from "./bridge.ts";
import { patchInto, el, grows, patch } from "./dom.ts";
import { type Inline, type Md, type Options, type Target, inline, parse, withoutHalfTyped } from "./markdown.ts";
import { whose } from "./place.ts";

export type Send = (call: Call) => void;

export class MarkdownView {
  readonly el = el("div", { class: "md" });
  #text = "";
  #raw: string[] = [];
  #settled = { at: 0, blocks: 0 };
  #send: Send;
  #options: Options;

  constructor(send: Send, options: Options = {}) {
    this.#send = send;
    this.#options = options;
  }

  update(text: string, live = false) {
    if (text.includes("\r")) text = text.replace(/\r\n?/g, "\n");
    if (!text.startsWith(this.#text.slice(0, this.#settled.at))) this.#settled = { at: 0, blocks: 0 };
    this.#text = text;
    const { at, blocks: first } = this.#settled;
    const rest = live ? withoutHalfTyped(text.slice(at)) : text.slice(at);
    const blocks = parse(rest, this.#options);
    blocks.forEach((block, i) => {
      if (this.#raw[first + i] === block.raw) return;
      this.#raw[first + i] = block.raw;
      const node = drawBlock(block, this.#send);
      const old = this.el.children[first + i];
      if (!old) this.el.append(node);
      else if (!patchInto(old, node)) old.replaceWith(node);
    });
    this.#raw.length = first + blocks.length;
    while (this.el.children.length > this.#raw.length) this.el.lastElementChild!.remove();
    const last = blocks.at(-2);
    if (last && live) this.#settled = { at: at + offset(rest, last.line), blocks: first + blocks.length - 2 };
  }
}

function offset(text: string, line: number): number {
  let at = 0;
  for (; line > 0; line--) at = text.indexOf("\n", at) + 1;
  return at;
}

function drawBlock(block: Md, send: Send): HTMLElement {
  switch (block.is) {
    case "p":
      return el("p", {}, ...drawInline(block.of, send));
    case "heading":
      return el(`h${Math.min(block.level + 1, 6)}` as "h2", {}, ...drawInline(block.of, send));
    case "code":
      return codeBlock(block.text, block.lang, send);
    case "quote":
      return el("blockquote", {}, ...block.of.map((inner) => drawBlock(inner, send)));
    case "rule":
      return el("hr");
    case "list": {
      const list = block.start === null ? el("ul") : el("ol");
      if (list instanceof HTMLOListElement && block.start !== null) list.start = block.start;
      for (const item of block.items) {
        const li = el("li", {}, ...item.of.map((inner) => drawBlock(inner, send)));
        if (item.done !== null) {
          const box = el("input", { label: item.done ? "Done" : "Not done" });
          box.type = "checkbox";
          box.checked = item.done;
          box.disabled = true;
          li.className = "task";
          li.prepend(box);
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
  const button = el("button", { class: "copy", label, onclick: () => copied(button, send, { call: "copy", text: text() }) }, "Copy");
  return button;
}

export function copied(button: HTMLButtonElement, send: Send, call: Call) {
  send(call);
  button.textContent = "Copied";
  setTimeout(() => (button.textContent = "Copy"), 1500);
}

export function diff(text: string): HTMLPreElement {
  const lines = text.split("\n").map((line) => {
    const file = /^(?:\+\+\+|---|diff |index )/.test(line);
    const kind = file || line.startsWith("@@") ? "at" : line[0] === "+" ? "add" : line[0] === "-" ? "del" : "";
    return el("span", { class: kind }, line || " ");
  });
  return el("pre", { class: "code diff" }, ...lines);
}
