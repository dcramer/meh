import type { IconName } from "../dom.ts";
import type { At, BlockRef, Id, ReplyPart, ReplyTo } from "../proto.ts";

const REPLY_OPENING_LIMIT = 400;
const REPLY_SELECTION_LIMIT = 2000;

export type SourceRef =
  | { is: "block"; at: BlockRef; name?: string }
  | { is: "file"; path: string; name?: string };

export interface ReplyMenuLine {
  icon: IconName;
  label: string;
  run: () => void;
}

export interface ReplyHit {
  replyTo: ReplyTo;
  snapshot?: string;
  copyText?: string;
  copyLabel?: string;
  extraLines?: ReplyMenuLine[];
}

export type TargetResolver = (at: Element, event?: MouseEvent) => ReplyHit | null;
export type SelectionResolver = (text: string, range: Range) => ReplyHit | null;

const targetResolvers = new WeakMap<Element, TargetResolver>();
const selectionResolvers = new WeakMap<Element, SelectionResolver>();

export function registerReplyTarget(node: Element, resolver: TargetResolver) {
  targetResolvers.set(node, resolver);
}

export function registerReplySelection(node: Element, resolver: SelectionResolver) {
  selectionResolvers.set(node, resolver);
}

export function registeredTargetAt(at: Element | null, event?: MouseEvent): ReplyHit | null {
  let cursor = at;
  while (cursor) {
    const resolver = targetResolvers.get(cursor);
    if (resolver) {
      const hit = resolver(at!, event);
      if (hit) return hit;
    }
    cursor = cursor.parentElement;
  }
  return null;
}

export function registeredSelectionTarget(selection: Selection | null): ReplyHit | null {
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) return null;
  return registeredSelectionRange(selection.getRangeAt(0), selection.toString());
}

export function registeredSelectionRange(range: Range | null, rawText?: string): ReplyHit | null {
  return registeredSelectionMatch(range, rawText)?.hit ?? null;
}

export function registeredSelectionMatch(
  range: Range | null,
  rawText?: string,
): { container: Element; hit: ReplyHit } | null {
  if (!range || range.collapsed) return null;
  const fullText = rawText ?? range.toString();
  if (!fullText.trim()) return null;
  const ancestor = elementOfNode(range.commonAncestorContainer);
  let cursor = ancestor;
  while (cursor) {
    const resolver = selectionResolvers.get(cursor);
    if (resolver) {
      const hit = resolver(fullText, range);
      if (hit) return { container: cursor, hit };
    }
    cursor = cursor.parentElement;
  }
  const container =
    nearestSelectionContainer(range.startContainer) ??
    nearestSelectionContainer(range.endContainer) ??
    uniqueSelectionContainerInside(ancestor, range);
  if (!container || !ancestor?.contains(container)) return null;
  const resolver = selectionResolvers.get(container);
  if (!resolver) return null;
  const clamped = clampRangeTo(range, container);
  if (!clamped) return null;
  if (clamped.toString().trim() !== range.toString().trim()) return null;
  const hit = resolver(fullText, clamped);
  return hit ? { container, hit } : null;
}

function elementOfNode(node: Node | null): Element | null {
  if (!node) return null;
  return node instanceof Element ? node : node.parentElement;
}

function nearestSelectionContainer(node: Node | null): Element | null {
  let cursor = elementOfNode(node);
  while (cursor) {
    if (selectionResolvers.has(cursor)) return cursor;
    cursor = cursor.parentElement;
  }
  return null;
}

function uniqueSelectionContainerInside(root: Element | null, range: Range): Element | null {
  if (!root) return null;
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT);
  let found: Element | null = null;
  while (walker.nextNode()) {
    const node = walker.currentNode as Element;
    if (!selectionResolvers.has(node) || !range.intersectsNode(node)) continue;
    if (found && !found.contains(node) && !node.contains(found)) return null;
    if (!found || found.contains(node)) found = node;
  }
  return found;
}

function firstTextNode(container: Element): Text | null {
  const walker = document.createTreeWalker(container, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    const text = walker.currentNode as Text;
    if ((text.nodeValue ?? "").trim()) return text;
  }
  return null;
}

function lastTextNode(container: Element): Text | null {
  const walker = document.createTreeWalker(container, NodeFilter.SHOW_TEXT);
  let last: Text | null = null;
  while (walker.nextNode()) {
    const text = walker.currentNode as Text;
    if ((text.nodeValue ?? "").trim()) last = text;
  }
  return last;
}

function clampRangeTo(range: Range, container: Element): Range | null {
  try {
    const clamped = range.cloneRange();
    if (!container.contains(clamped.startContainer)) {
      const first = firstTextNode(container);
      if (first) clamped.setStart(first, 0);
      else clamped.setStart(container, 0);
    }
    if (!container.contains(clamped.endContainer)) {
      const last = lastTextNode(container);
      if (last) clamped.setEnd(last, last.length);
      else clamped.setEnd(container, container.childNodes.length);
    }
    return clamped.collapsed ? null : clamped;
  } catch {
    return null;
  }
}

export function clampChars(text: string, limit: number): string {
  const trimmed = text.trim();
  const chars = [...trimmed];
  if (chars.length <= limit) return trimmed;
  const prefix = chars.slice(0, limit).join("");
  const lastSpace = prefix.search(/\s[^\s]*$/);
  const cut = lastSpace >= Math.floor(limit / 2) ? prefix.slice(0, lastSpace) : prefix;
  return `${cut.trimEnd()}…`;
}

function plainOpening(text: string): string {
  const prose: string[] = [];
  let inCode = false;
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (line.startsWith("```") || line.startsWith("~~~")) {
      inCode = !inCode;
      continue;
    }
    if (inCode || !line || line.startsWith("|")) continue;
    const cleaned = line
      .replace(/^[#>]+\s+/, "")
      .replace(/^(?:\d+[.)]|[-*+])\s+/, "")
      .replace(/\[([^\[\]]+)\]\([^)]+\)/g, "$1")
      .replace(/\*\*/g, "")
      .replace(/`/g, "")
      .trim();
    if (cleaned) prose.push(cleaned);
  }
  if (prose.length) return prose.join(" ");
  return text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line && !line.startsWith("```") && !line.startsWith("~~~"))
    .join("\n");
}

export const replyOpening = (text: string): string => clampChars(plainOpening(text), REPLY_OPENING_LIMIT);
export const replySelection = (text: string): string => clampChars(text, REPLY_SELECTION_LIMIT);
export const replySnippet = (text: string): string => text.trim().replace(/\s+/g, " ");

export function replyHighlightWords(reply: ReplyTo): string[] {
  if (reply.part?.is !== "selection") return [];
  const excerpt = reply.excerpt ?? "";
  const lines = excerpt
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  if (excerpt.endsWith("…") && lines.length) {
    const trimmed = lines.at(-1)!.replace(/…+$/, "").trimEnd();
    if (trimmed) lines[lines.length - 1] = trimmed;
    else lines.pop();
  }
  return lines;
}

export function messageReplyTo(id: Id, seq: number, excerpt: string, isSelection: boolean): ReplyTo {
  return {
    to: { is: "message", id, seq },
    ...(isSelection && { part: { is: "selection" } }),
    excerpt,
  };
}

export function formatArtifactRef(at: BlockRef): At {
  return `${at.seq}.${at.index}`;
}

export function parseArtifactRef(at: At): BlockRef | null {
  const dot = at.indexOf(".");
  if (dot <= 0) return null;
  const seq = Number(at.slice(0, dot));
  const index = Number(at.slice(dot + 1));
  if (!Number.isInteger(seq) || seq <= 0 || !Number.isInteger(index) || index < 0) return null;
  return { seq, index };
}

export function blockReplyTo(at: BlockRef, name: string, part?: ReplyPart, excerpt = ""): ReplyTo {
  return {
    to: { is: "block", at: formatArtifactRef(at), ...(name && { name }) },
    ...(part && { part }),
    ...(excerpt && { excerpt }),
  };
}

export function fileReplyTo(path: string, name: string, part?: ReplyPart, excerpt = ""): ReplyTo {
  return {
    to: { is: "file", path, ...(name && { name }) },
    ...(part && { part }),
    ...(excerpt && { excerpt }),
  };
}

export function sourceReplyTo(source: SourceRef, part?: ReplyPart, excerpt = ""): ReplyTo {
  if (source.is === "block") return blockReplyTo(source.at, source.name ?? "", part, excerpt);
  return fileReplyTo(source.path, source.name ?? "", part, excerpt);
}

export function sourceFromIts(its: { ref: BlockRef; name: string; path?: string }): SourceRef | null {
  if (its.ref.seq > 0) return { is: "block", at: its.ref, name: its.name };
  if (its.path) return { is: "file", path: its.path, name: its.name };
  return null;
}

export function replyPartDetail(part: ReplyPart | undefined): string {
  if (!part) return "";
  switch (part.is) {
    case "selection":
      if (part.section?.trim()) return replySnippet(part.section);
      if (part.from !== undefined) return formatLines(part.from, part.to ?? part.from);
      return "";
    case "prose":
      if (part.section?.trim()) return replySnippet(part.section);
      if (part.line !== undefined) return `line ${part.line}`;
      return "";
    case "lines":
      return formatLines(part.from, part.to);
    case "element":
      if (part.label.trim()) return replySnippet(part.label);
      if (part.tag?.trim()) return `<${replySnippet(part.tag)}>`;
      return "";
    case "spot":
      return "point";
    case "area":
      return "area";
    case "mesh":
      if (part.name?.trim()) return replySnippet(part.name);
      if (part.node !== undefined) return `part #${part.node}`;
      return "3D model";
    case "unknown":
      return "";
  }
}

export function replySummaryText(reply: ReplyTo): string {
  const snippet = replySnippet(reply.excerpt ?? "");
  if (reply.to.is === "block" || reply.to.is === "file" || reply.to.is === "living_artifact") {
    const name =
      reply.to.name ||
      (reply.to.is === "file"
        ? reply.to.path.split(/[/\\]/).pop() ?? reply.to.path
        : reply.to.is === "living_artifact"
          ? "Artifact"
          : "File");
    const detail = replyPartDetail(reply.part);
    return [name, detail, snippet].filter(Boolean).join(" · ");
  }
  return snippet;
}

function formatLines(from: number, to: number): string {
  const [start, end] = from <= to ? [from, to] : [to, from];
  return start === end ? `line ${start}` : `lines ${start}–${end}`;
}
