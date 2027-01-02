import { IN_THREAD } from "./cards/component.ts";
import { drawValue } from "./cards/data.ts";
import { drawChanges } from "./cards/diff.ts";
import { el, isNewTab } from "./dom.ts";
import type { ViewContext } from "./item-view.ts";
import { linked } from "./links.ts";
import { target } from "./markdown.ts";
import { type Send, codeBlock, diff } from "./markdown-view.ts";
import type { Block, Step } from "./proto.ts";
import { followHost } from "./remote-host.ts";
import * as words from "./formatters.ts";

const LINES_AT_FIRST = 20;

const wholes = new WeakMap<Element, () => void>();

export function showsPart<E extends HTMLElement>(node: E, showWhole: () => void): E {
  node.dataset.part = "";
  wholes.set(node, showWhole);
  return node;
}

export function showWholeParts(node: Element): boolean {
  const parts = [node, ...node.querySelectorAll("[data-part]")].flatMap((part) => wholes.get(part) ?? []);
  for (const showWhole of parts) showWhole();
  return parts.length > 0;
}

const shortLinkName = (block: Extract<Block, { type: "resource_link" }>): string => {
  const name = block.name.trim();
  if (name && !/^(?:file:|\/|~[/\\]|[a-z]:[/\\])/i.test(name)) return name;
  const raw = name || block.uri;
  const part = raw.split(/[?#]/)[0]!.replace(/[/\\]+$/, "").split(/[/\\]/).pop() || raw;
  try {
    return decodeURIComponent(part);
  } catch {
    return part;
  }
};

export function drawResourceLink(
  block: Extract<Block, { type: "resource_link" }>,
  send: Send,
  open?: { seq: number; index: number; hasPanel: boolean },
): HTMLElement {
  if (block.resource && open && open.seq > 0) {
    const label = shortLinkName(block);
    const detail = `${open.seq}/${open.index}`;
    return el(
      "p",
      { class: "step-link" },
      el(
        "button",
        {
          class: "link",
          onclick: (event: MouseEvent) => {
            const inTab = open.hasPanel && isNewTab(event);
            send({ call: "openPanel", name: "resource", detail, ...(inTab && { inTab: true }) });
          },
        },
        label,
      ),
    );
  }
  const to = target(block.uri);
  if (to && "url" in to) {
    const name = block.name.trim();
    const link = linked(el("button", { class: "link" }, name || words.address(to.url)), to.url, send);
    if (!name) followHost(link, to.url);
    return el("p", { class: "step-link" }, link);
  }
  return el("p", { class: "step-link" }, el("code", {}, shortLinkName(block)));
}

export function drawOutput(command: string, text: string, id: string, { send, opened }: ViewContext): HTMLElement {
  const lines = text.split("\n");
  const key = `all ${id}`;
  const end = command !== "";
  const long = lines.length > LINES_AT_FIRST && !opened.has(key);
  const some = long ? (end ? lines.slice(-LINES_AT_FIRST) : lines.slice(0, LINES_AT_FIRST)).join("\n") : text;
  const say = (words: string) => [command, words].filter(Boolean).join("\n");
  const box = codeBlock(say(some), "", send);
  if (!long) return box;
  const showAll = () => {
    opened.add(key);
    const all = codeBlock(say(text), "", send);
    const pre = all.querySelector("pre")!;
    pre.style.maxHeight = `${box.querySelector("pre")!.clientHeight}px`;
    box.replaceWith(all);
    if (end) pre.scrollTop = pre.scrollHeight;
    more.replaceWith();
    delete part.dataset.part;
    wholes.delete(part);
    return pre;
  };
  const more = el("button", { class: "link", onclick: () => showAll().focus({ preventScroll: true }) }, `Show all ${lines.length} lines`);
  const part = showsPart(el("div", {}, box, more), showAll);
  return part;
}

function drawDiff(text: string): HTMLElement {
  const box = drawChanges(text, IN_THREAD);
  return box.dataset.cut ? showsPart(box, () => box.replaceWith(diff(text))) : box;
}

export function drawStepBody(step: Step, whole: Step | null, id: string, seq: number, context: ViewContext): HTMLElement[] {
  const { send } = context;
  const code = words.exitCode(step);
  const text = words.withoutColours(whole ? words.output(whole) : "").replace(/^Exit code \d+\n?/, code === null ? "$&" : "").trimEnd();
  const values = (whole?.brief?.is_gone ? [] : (whole?.result ?? [])).flatMap((block) => (block.type === "structured" ? [drawValue(block.value, IN_THREAD)] : []));
  const links = ((whole ?? step).result ?? []).flatMap((block, index) =>
    block.type === "resource_link" ? [drawResourceLink(block, send, { seq, index, hasPanel: context.hasPanel })] : [],
  );
  const command = `$ ${(whole ?? step).subject.trim()}${whole?.brief?.is_cut ? "…" : ""}`;
  const missing = whole && words.missing(whole);
  const shown = step.action === "run" ? drawOutput(command, text, id, context)
    : !text ? null
    : step.action === "edit" && /^@@ /m.test(text) ? drawDiff(text)
    : drawOutput("", text, id, context);
  return [
    shown,
    missing && el("p", {}, missing),
    code !== null && words.testResult(step) && el("p", {}, `Exited with ${words.withCode(code)}.`),
    ...values,
    ...links,
  ].filter((node): node is HTMLElement => !!node);
}

export function drawStepOutput(whole: Step, id: string, seq: number, context: ViewContext): HTMLElement {
  const parts = drawStepBody(whole, whole, id, seq, context);
  if (!parts.length) parts.push(el("p", { class: "widget-quiet" }, "No output."));
  return el("div", { class: "widget-raw-output" }, ...parts);
}
