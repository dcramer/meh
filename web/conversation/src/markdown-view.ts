import type { Call } from "./bridge.ts";
import { el } from "./dom.ts";
import { arrive } from "./motion.ts";
import { type Inline, type Md, type Options, type Target, inline, parse } from "./markdown.ts";

export type Send = (call: Call) => void;

/** Markdown that can grow. Blocks that didn't change keep their elements, and any selection in them. */
export class MarkdownView {
  readonly el = el("div", { class: "md" });
  #raw: string[] = [];
  #send: Send;
  #options: Options;

  constructor(send: Send, options: Options = {}) {
    this.#send = send;
    this.#options = options;
  }

  update(text: string) {
    const blocks = parse(text, this.#options);
    const growing = this.#raw.length > 0;
    blocks.forEach((block, i) => {
      if (this.#raw[i] === block.raw) return;
      const old = this.el.children[i];
      const node = drawBlock(block, this.#send);
      if (old) old.replaceWith(node);
      else {
        this.el.append(node);
        if (growing) arrive(node);
      }
    });
    while (this.el.children.length > blocks.length) this.el.lastElementChild!.remove();
    this.#raw = blocks.map((block) => block.raw);
  }
}

function drawBlock(block: Md, send: Send): HTMLElement {
  switch (block.is) {
    case "p":
      return el("p", {}, ...drawInline(block.of, send));
    case "heading":
      // The thread's title is the h1.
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

/** One line of someone's words, which may have `code` or a link in it. */
export function drawSaid(text: string, send: Send): Node[] {
  return drawInline(inline(text), send);
}

/**
 * A button that looks like a link. It has no `href`, so there is no way to leave this
 * page with it: the host opens the address.
 */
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
  const elsewhere = "url" in to && disguised(node.textContent ?? "", to.url);
  return elsewhere ? el("span", {}, node, ` (${elsewhere})`) : node;
}

/** The real host, when the label reads like an address on another one. */
export function disguised(label: string, url: string): string | null {
  const shown = /^\s*(?:https?:\/\/)?((?:[a-z0-9-]+\.)+[a-z]{2,})(?=[/:?#\s]|$)/i.exec(label)?.[1]?.toLowerCase();
  const { hostname } = new URL(url);
  const bare = (host: string) => host.replace(/^www\./, "");
  return shown && hostname && bare(shown) !== bare(hostname) ? hostname : null;
}

export function codeBlock(text: string, lang: string, send: Send): HTMLElement {
  const isDiff = /^(?:diff|patch|udiff)$/.test(lang);
  const pre = isDiff ? diff(text) : el("pre", { class: "code" }, el("code", {}, text));
  pre.tabIndex = 0;
  const copy = el("button", { class: "copy", onclick: () => copied(copy, send, { call: "copy", text }) }, "Copy");
  return el("div", { class: "codebox" }, pre, copy);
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
