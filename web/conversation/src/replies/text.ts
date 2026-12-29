import type { ReplyPart } from "../proto.ts";
import {
  type SourceRef,
  registerReplySelection,
  registerReplyTarget,
  replyOpening,
  replySelection,
  replySnippet,
  sourceReplyTo,
} from "./targets.ts";

const PROSE_BLOCKS = "h1, h2, h3, h4, h5, h6, p, li, blockquote, pre, tr";
const HEADINGS = "h1, h2, h3, h4, h5, h6";

export function registerCardTarget(node: Element, source: SourceRef) {
  registerReplyTarget(node, () => ({
    replyTo: sourceReplyTo(source),
  }));
}

export function registerProseTarget(container: HTMLElement, source: SourceRef) {
  registerReplySelection(container, (selection, range) => {
    if (!container.contains(range.commonAncestorContainer)) return null;
    const selected = selection.toString().trim();
    if (!selected) return null;
    const startEl = elementOf(range.startContainer);
    const endEl = elementOf(range.endContainer);
    const section = sectionBefore(container, startEl);
    const from = lineOf(container, startEl);
    const to = lineOf(container, endEl) ?? from;
    const part: ReplyPart = {
      is: "selection",
      ...(section && { section }),
      ...(from !== undefined && { from }),
      ...(to !== undefined && { to }),
    };
    return {
      replyTo: sourceReplyTo(source, part, replySelection(selected)),
      copyText: selected,
    };
  });

  registerReplyTarget(container, (at) => {
    if (!container.contains(at)) return null;
    const block = closestInside(at, PROSE_BLOCKS, container);
    if (!block) {
      return { replyTo: sourceReplyTo(source) };
    }
    const text = (block.textContent ?? "").trim();
    if (!text) {
      return { replyTo: sourceReplyTo(source) };
    }
    const section = block.matches(HEADINGS) ? replySnippet(text) : sectionBefore(container, block);
    const line = lineOf(container, block);
    const part: ReplyPart = {
      is: "prose",
      ...(section && { section }),
      ...(line !== undefined && { line }),
    };
    return {
      replyTo: sourceReplyTo(source, part, replyOpening(text)),
      copyText: text,
    };
  });
}

export function registerCodeTarget(container: HTMLElement, source: SourceRef) {
  registerReplySelection(container, (selection, range) => {
    if (!container.contains(range.commonAncestorContainer)) return null;
    const selected = selection.toString().trim();
    if (!selected) return null;
    const from = codeLineAtBoundary(container, range.startContainer, range.startOffset);
    const to = codeLineAtBoundary(container, range.endContainer, range.endOffset) ?? from;
    const part: ReplyPart = {
      is: "selection",
      ...(from !== undefined && { from }),
      ...(to !== undefined && { to }),
    };
    return {
      replyTo: sourceReplyTo(source, part, replySelection(selected)),
      copyText: selected,
    };
  });

  registerReplyTarget(container, (at, event) => {
    if (!container.contains(at)) return null;
    const hit = codeLineAtPoint(container, at, event);
    if (!hit) {
      return { replyTo: sourceReplyTo(source) };
    }
    const part: ReplyPart = { is: "lines", from: hit.line, to: hit.line };
    return {
      replyTo: sourceReplyTo(source, part, replyOpening(hit.text)),
      ...(hit.text && { copyText: hit.text }),
    };
  });
}

export function registerTableTarget(container: HTMLElement, source: SourceRef) {
  registerReplySelection(container, (selection, range) => {
    if (!container.contains(range.commonAncestorContainer)) return null;
    const selected = selection.toString().trim();
    if (!selected) return null;
    const row = closestInside(elementOf(range.startContainer), "tr", container);
    const rowLine = row ? rowNumberOf(container, row) : undefined;
    const part: ReplyPart = {
      is: "selection",
      ...(rowLine !== undefined && { from: rowLine, to: rowLine }),
    };
    return {
      replyTo: sourceReplyTo(source, part, replySelection(selected)),
      copyText: selected,
    };
  });

  registerReplyTarget(container, (at) => {
    if (!container.contains(at)) return null;
    const row = closestInside(at, "tr", container);
    if (!row) {
      return { replyTo: sourceReplyTo(source) };
    }
    const cells = [...row.querySelectorAll("th, td")].map((cell) => replySnippet(cell.textContent ?? "")).filter(Boolean);
    const excerpt = cells.join(" | ");
    const line = rowNumberOf(container, row);
    const part: ReplyPart = {
      is: "prose",
      ...(line !== undefined && { line }),
    };
    return {
      replyTo: sourceReplyTo(source, part, replyOpening(excerpt)),
      ...(excerpt && { copyText: excerpt }),
    };
  });
}

function elementOf(node: Node | null): Element | null {
  if (!node) return null;
  return node instanceof Element ? node : node.parentElement;
}

function closestInside(at: Element | null, selector: string, container: HTMLElement): HTMLElement | null {
  const found = at?.closest<HTMLElement>(selector) ?? null;
  return found && container.contains(found) ? found : null;
}

function lineOf(container: HTMLElement, at: Element | null): number | undefined {
  let cursor = at;
  while (cursor && container.contains(cursor)) {
    const raw = (cursor as HTMLElement).dataset?.line;
    if (raw) {
      const parsed = Number(raw);
      if (Number.isInteger(parsed) && parsed > 0) return parsed;
    }
    if (cursor === container) break;
    cursor = cursor.parentElement;
  }
  return undefined;
}

function sectionBefore(container: HTMLElement, at: Element | null): string | undefined {
  if (!at) return undefined;
  let last: string | undefined;
  for (const heading of container.querySelectorAll(HEADINGS)) {
    if (heading === at || heading.contains(at)) return replySnippet(heading.textContent ?? "") || undefined;
    const pos = heading.compareDocumentPosition(at);
    if (pos & Node.DOCUMENT_POSITION_FOLLOWING) {
      const label = replySnippet(heading.textContent ?? "");
      if (label) last = label;
    } else {
      break;
    }
  }
  return last;
}

function rowNumberOf(container: HTMLElement, row: Element): number | undefined {
  const rows: Element[] = [...container.querySelectorAll("tr")];
  const index = rows.indexOf(row);
  return index >= 0 ? index + 1 : undefined;
}

function codeLineAtBoundary(container: HTMLElement, node: Node, offset: number): number | undefined {
  const diffSpan = closestInside(elementOf(node), "span[data-line]", container);
  if (diffSpan) {
    const parsed = Number(diffSpan.dataset.line);
    if (Number.isInteger(parsed) && parsed > 0) return parsed;
  }
  try {
    const before = document.createRange();
    before.setStart(container, 0);
    before.setEnd(node, offset);
    const text = before.toString();
    let lines = 1;
    for (let i = 0; i < text.length; i++) if (text.charCodeAt(i) === 10) lines++;
    return lines;
  } catch {
    return undefined;
  }
}

function codeLineAtPoint(
  container: HTMLElement,
  at: Element,
  event?: MouseEvent,
): { line: number; text: string } | null {
  const diffSpan = closestInside(at, "span[data-line]", container);
  if (diffSpan) {
    const line = Number(diffSpan.dataset.line);
    if (Number.isInteger(line) && line > 0) {
      return { line, text: (diffSpan.textContent ?? "").trim() };
    }
  }
  const lines = (container.textContent ?? "").split("\n");
  if (!lines.length) return null;
  if (event) {
    const lineFromCaret = caretLine(container, event.clientX, event.clientY);
    if (lineFromCaret !== undefined) {
      const clamped = Math.max(1, Math.min(lines.length, lineFromCaret));
      return { line: clamped, text: (lines[clamped - 1] ?? "").trim() };
    }
    const style = getComputedStyle(container);
    const lineHeight = parseFloat(style.lineHeight) || parseFloat(style.fontSize) * 1.45 || 18;
    const paddingTop = parseFloat(style.paddingTop) || 0;
    const y = event.clientY - container.getBoundingClientRect().top + container.scrollTop - paddingTop;
    const index = Math.max(0, Math.min(lines.length - 1, Math.floor(y / lineHeight)));
    return { line: index + 1, text: (lines[index] ?? "").trim() };
  }
  return { line: 1, text: (lines[0] ?? "").trim() };
}

function caretLine(container: HTMLElement, x: number, y: number): number | undefined {
  const doc = document as Document & {
    caretPositionFromPoint?: (x: number, y: number) => { offsetNode: Node; offset: number } | null;
    caretRangeFromPoint?: (x: number, y: number) => Range | null;
  };
  let node: Node | null = null;
  let offset = 0;
  if (doc.caretPositionFromPoint) {
    const pos = doc.caretPositionFromPoint(x, y);
    if (pos) {
      node = pos.offsetNode;
      offset = pos.offset;
    }
  } else if (doc.caretRangeFromPoint) {
    const range = doc.caretRangeFromPoint(x, y);
    if (range) {
      node = range.startContainer;
      offset = range.startOffset;
    }
  }
  if (!node || !container.contains(node)) return undefined;
  return codeLineAtBoundary(container, node, offset);
}
