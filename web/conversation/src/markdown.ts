export type Inline =
  | { is: "text"; text: string }
  | { is: "code"; text: string }
  | { is: "strong" | "em" | "del"; of: Inline[] }
  | { is: "link"; to: Target; of: Inline[] }
  | { is: "break" };

export type Target = { url: string } | { path: string };

export type Md = { raw: string; line: number } & (
  | { is: "p"; of: Inline[] }
  | { is: "heading"; level: number; of: Inline[] }
  | { is: "code"; lang: string; text: string }
  | { is: "quote"; of: Md[] }
  | { is: "list"; start: number | null; items: { done: boolean | null; of: Md[] }[] }
  | { is: "table"; align: Align[]; head: Inline[][]; rows: Inline[][][] }
  | { is: "rule" }
);

export type Align = "left" | "center" | "right" | null;

export interface Options {
  plain?: boolean;
}

const DEEPEST = 12;

const FENCE = /^ {0,3}(`{3,}|~{3,})\s*([^`]*)$/;
const HEADING = /^ {0,3}(#{1,6})(?:\s+(.*?))?(?:\s+#+)?\s*$/;
const RULE = /^ {0,3}(?:(?:-\s*){3,}|(?:\*\s*){3,}|(?:_\s*){3,})$/;
const ITEM = /^(\s*)([-*+]|\d{1,9}[.)])(?:(\s+)(.*))?$/;
const QUOTE = /^ {0,3}> ?/;
const DIVIDER = /^\|?\s*:?-+:?\s*(?:\|\s*:?-+:?\s*)*\|?$/;

export function parse(source: string, options: Options = {}): Md[] {
  return blocks(source.replace(/\r\n?/g, "\n").split("\n"), options, 0);
}

const LONGEST_HELD_BACK = 240;
const ONLY_MARKS = /^\s*(?:[-*_#>`~+=|\s]{1,8}|\d{1,9}[.)]?\s*)$/;

export function withoutHalfTyped(source: string): string {
  const lines = source.split("\n");
  const last = lines.length - 1;
  let fence = "";
  let start = 0;
  lines.forEach((line, i) => {
    const mark = FENCE.exec(line)?.[1];
    if (fence) {
      if (mark && mark[0] === fence[0] && mark.length >= fence.length && !line.trim().slice(mark.length)) [fence, start] = ["", i + 1];
    } else if (mark) fence = mark;
    else if (!line.trim()) start = i + 1;
    else if (ITEM.test(line) || HEADING.test(line)) start = i;
  });
  const before = (line: number) => lines.slice(0, line).join("\n");
  if (fence) return last > 0 && /^\s*[`~]+$/.test(lines[last]!) && !FENCE.test(lines[last]!) ? before(last) : source;
  if (ONLY_MARKS.test(lines[last]!)) return before(last);
  if (/^\s*\|/.test(lines[start] ?? "") && (last === start || (last === start + 1 && /^[\s|:-]*$/.test(lines[last]!) && !isTable(lines, start)))) return before(start);
  const text = lines.slice(start).join("\n");
  const open = unfinished(text);
  return open < 0 ? source : source.slice(0, source.length - text.length + open);
}

function unfinished(text: string): number {
  let i = 0;
  const waits = () => text.length - i <= LONGEST_HELD_BACK;
  while (i < text.length) {
    const char = text[i]!;
    if (char === "\\") i += 2;
    else if (char === "`") {
      const run = /^`+/.exec(text.slice(i, i + 64))![0];
      const end = findRun(text, run, i + run.length);
      if (end < 0 && waits()) return i;
      i = end < 0 ? i + run.length : end + run.length;
    } else if (char === "*" || char === "_" || char === "~") {
      const mark = text[i + 1] === char ? char + char : char;
      const atEnd = i + mark.length === text.length && !WORD.test(text[i - 1] ?? " ");
      if (atEnd && waits()) return i;
      const end = mark !== "~" && opens(text, i, mark) ? findClose(text, mark, i + mark.length) : 0;
      if (end === -2 && waits()) return i;
      i = end > 0 ? end + mark.length : i + mark.length;
    } else if (char === "[") {
      const link = readLink(text, i);
      const half = /^\[[^\]\n]*(?:\](?:\([^)\n]*)?)?$/.test(text.slice(i));
      if (!link && half && waits()) return i;
      i = link ? link.end : i + 1;
    } else i++;
  }
  return -1;
}

function blocks(lines: string[], options: Options, depth: number): Md[] {
  const out: Md[] = [];
  const plain = options.plain ?? false;
  let i = 0;
  const raw = (from: number) => lines.slice(from, i).join("\n");

  while (i < lines.length) {
    const line = lines[i]!;
    const from = i;
    if (!line.trim()) {
      i++;
      continue;
    }

    const fence = FENCE.exec(line);
    if (fence) {
      const mark = fence[1]!;
      const close = new RegExp(`^ {0,3}${mark[0]}{${mark.length},}\\s*$`);
      const text: string[] = [];
      i++;
      while (i < lines.length && !close.test(lines[i]!)) text.push(lines[i++]!);
      i++;
      out.push({ raw: raw(from), line: from, is: "code", lang: fence[2]!.trim().split(/\s/)[0]!, text: text.join("\n") });
      continue;
    }

    if (!plain && depth < DEEPEST) {
      const heading = HEADING.exec(line);
      if (heading) {
        i++;
        out.push({ raw: raw(from), line: from, is: "heading", level: heading[1]!.length, of: inline(heading[2] ?? "", options) });
        continue;
      }
      if (RULE.test(line)) {
        i++;
        out.push({ raw: raw(from), line: from, is: "rule" });
        continue;
      }
      if (QUOTE.test(line)) {
        const inner: string[] = [];
        while (i < lines.length && (QUOTE.test(lines[i]!) || (lines[i]!.trim() && !startsBlock(lines, i)))) {
          inner.push(lines[i++]!.replace(QUOTE, ""));
        }
        out.push({ raw: raw(from), line: from, is: "quote", of: blocks(inner, options, depth + 1) });
        continue;
      }
      if (ITEM.test(line)) {
        out.push(list());
        continue;
      }
      if (isTable(lines, i)) {
        out.push(table());
        continue;
      }
    }

    const text: string[] = [line];
    i++;
    while (i < lines.length && lines[i]!.trim() && !(plain ? FENCE.test(lines[i]!) : startsBlock(lines, i))) {
      text.push(lines[i++]!);
    }
    const joined = plain ? text.join("\n") : text.map((l) => l.trimStart()).join("\n").trimEnd();
    out.push({ raw: raw(from), line: from, is: "p", of: inline(joined, options) });
  }
  return out;

  function list(): Md {
    const from = i;
    const first = ITEM.exec(lines[i]!)!;
    const outer = first[1]!.length;
    const ordered = /\d/.test(first[2]!);
    const items: { done: boolean | null; of: Md[] }[] = [];

    while (i < lines.length) {
      const item = ITEM.exec(lines[i]!);
      if (!item || item[1]!.length > outer + 1 || item[1]!.length < outer || /\d/.test(item[2]!) !== ordered) break;
      if (RULE.test(lines[i]!)) break;
      const indent = item[1]!.length + item[2]!.length + Math.min(item[3]?.length ?? 1, 4);
      const inner = [item[4] ?? ""];
      i++;
      while (i < lines.length) {
        const next = lines[i]!;
        if (!next.trim()) {
          const after = lines.slice(i + 1, i + 3).find((l) => l.trim());
          if (after === undefined || indentOf(after) < Math.min(indent, outer + 2)) break;
          inner.push("");
        } else if (indentOf(next) >= indent) {
          inner.push(next.slice(indent));
        } else if (indentOf(next) >= outer + 2) {
          inner.push(next.trimStart());
        } else if (!ITEM.test(next) && !startsBlock(lines, i) && lines[i - 1]!.trim()) {
          inner.push(next.trimStart());
        } else {
          break;
        }
        i++;
      }
      const task = /^\[([ xX])\]\s+/.exec(inner[0]!);
      if (task) inner[0] = inner[0]!.slice(task[0].length);
      items.push({ done: task ? task[1] !== " " : null, of: blocks(inner, options, depth + 1) });
      let next = i;
      while (next < lines.length && !lines[next]!.trim()) next++;
      if (next > i && next < lines.length && ITEM.test(lines[next]!) && indentOf(lines[next]!) === outer) i = next;
    }
    return { raw: raw(from), line: from, is: "list", start: ordered ? parseInt(first[2]!, 10) : null, items };
  }

  function table(): Md {
    const from = i;
    const head = cells(lines[i]!);
    const align = cells(lines[i + 1]!).map((cell): Align => {
      const left = cell.startsWith(":");
      return cell.endsWith(":") ? (left ? "center" : "right") : left ? "left" : null;
    });
    const rows: Inline[][][] = [];
    i += 2;
    while (i < lines.length && lines[i]!.trim() && lines[i]!.includes("|")) {
      const row = cells(lines[i++]!);
      rows.push(head.map((_, at) => inline(row[at] ?? "", options)));
    }
    return { raw: raw(from), line: from, is: "table", align, head: head.map((cell) => inline(cell, options)), rows };
  }
}

function startsBlock(lines: string[], i: number): boolean {
  const line = lines[i]!;
  const item = ITEM.exec(line);
  return (
    FENCE.test(line) ||
    HEADING.test(line) ||
    RULE.test(line) ||
    QUOTE.test(line) ||
    (item !== null && !!item[4] && (/^[-*+]$/.test(item[2]!) || /^1[.)]$/.test(item[2]!))) ||
    isTable(lines, i)
  );
}

function isTable(lines: string[], i: number): boolean {
  const next = lines[i + 1];
  if (next === undefined || !lines[i]!.includes("|") || !next.includes("-") || !DIVIDER.test(next.trim())) return false;
  return cells(lines[i]!).length === cells(next).length;
}

function cells(line: string): string[] {
  const trimmed = line.trim().replace(/^\|/, "").replace(/(?<!\\)\|$/, "");
  return trimmed.split(/(?<!\\)\|/).map((cell) => cell.trim().replace(/\\\|/g, "|"));
}

const indentOf = (line: string) => line.length - line.trimStart().length;

const ESCAPABLE = /[!-/:-@[-`{-~]/;
const WORD = /[\p{L}\p{N}_]/u;

export function inline(source: string, options: Options = {}, depth = 0): Inline[] {
  const plain = options.plain ?? false;
  const out: Inline[] = [];
  let text = "";
  let i = 0;
  const absent = new Set<string>();

  const flush = () => {
    if (text) out.push({ is: "text", text });
    text = "";
  };
  const push = (node: Inline) => {
    flush();
    out.push(node);
  };

  while (i < source.length) {
    const char = source[i]!;

    if (char === "`") {
      const run = /^`+/.exec(source.slice(i, i + 64))![0];
      const end = absent.has(run) ? -1 : findRun(source, run, i + run.length);
      if (end < 0) {
        absent.add(run);
        text += run;
        i += run.length;
      } else {
        const code = source.slice(i + run.length, end).replace(/\n/g, " ");
        push({ is: "code", text: /^ .*[^ ].* $/.test(code) ? code.slice(1, -1) : code });
        i = end + run.length;
      }
      continue;
    }

    if ((char === "h" || char === "H") && !WORD.test(source[i - 1] ?? " ")) {
      const found = /^https?:\/\/[^\s<>"`]+/i.exec(source.slice(i, i + 2048));
      const url = found && trimUrl(found[0]);
      const to = url ? target(url) : null;
      if (url && to) {
        push({ is: "link", to, of: [{ is: "text", text: url }] });
        i += url.length;
        continue;
      }
    }

    if (char === "\n") {
      const hard = plain || text.endsWith("  ");
      text = text.trimEnd();
      if (hard) push({ is: "break" });
      else text += " ";
      i++;
      continue;
    }

    if (plain || depth >= DEEPEST) {
      text += char;
      i++;
      continue;
    }

    if (char === "\\") {
      const next = source[i + 1];
      if (next === "\n") {
        push({ is: "break" });
        i += 2;
      } else if (next && ESCAPABLE.test(next)) {
        text += next;
        i += 2;
      } else {
        text += char;
        i++;
      }
      continue;
    }

    if (char === "<") {
      const auto = /^<((?:https?:\/\/|mailto:)[^\s<>]+)>/i.exec(source.slice(i, i + 2048));
      const to = auto && target(auto[1]!);
      if (auto && to) {
        push({ is: "link", to, of: [{ is: "text", text: auto[1]! }] });
        i += auto[0].length;
        continue;
      }
    }

    if (char === "[" || (char === "!" && source[i + 1] === "[")) {
      const link = readLink(source, char === "!" ? i + 1 : i);
      if (link) {
        const to = target(link.to);
        const label = inline(link.label, options, depth + 1).flatMap(unlinked);
        if (to) push({ is: "link", to, of: label.length ? label : [{ is: "text", text: link.to }] });
        else push({ is: "text", text: source.slice(i, link.end) });
        i = link.end;
        continue;
      }
    }

    if (char === "*" || char === "_" || (char === "~" && source[i + 1] === "~")) {
      const mark = source[i + 1] === char ? char + char : char;
      const end = absent.has(mark) || !opens(source, i, mark) ? -1 : findClose(source, mark, i + mark.length);
      if (end > 0) {
        const is = char === "~" ? "del" : mark.length === 2 ? "strong" : "em";
        push({ is, of: inline(source.slice(i + mark.length, end), options, depth + 1) });
        i = end + mark.length;
      } else {
        if (end === -2) absent.add(mark);
        text += mark;
        i += mark.length;
      }
      continue;
    }

    text += char;
    i++;
  }
  flush();
  return out;
}

function unlinked(node: Inline): Inline[] {
  return node.is === "link" ? node.of : [node];
}

function findRun(source: string, run: string, from: number): number {
  for (let at = source.indexOf(run, from); at >= 0; ) {
    let end = at + run.length;
    while (source[end] === "`") end++;
    if (end - at === run.length) return at;
    at = source.indexOf(run, end);
  }
  return -1;
}

function opens(source: string, i: number, mark: string): boolean {
  const after = source[i + mark.length];
  if (!after || /\s/.test(after)) return false;
  return mark[0] !== "_" || !WORD.test(source[i - 1] ?? " ");
}

function findClose(source: string, mark: string, from: number): number {
  const char = mark[0]!;
  for (let at = from; at < source.length; at++) {
    if (source[at] === "\\") {
      at++;
      continue;
    }
    if (source[at] === "`") {
      const run = /^`+/.exec(source.slice(at, at + 64))![0];
      const end = findRun(source, run, at + run.length);
      at = end < 0 ? at + run.length - 1 : end + run.length - 1;
      continue;
    }
    if (source[at] !== char) continue;
    let end = at;
    while (source[end] === char) end++;
    const length = end - at;
    const closes = !/\s/.test(source[at - 1] ?? " ") && (char !== "_" || !WORD.test(source[end] ?? " "));
    if (closes && at > from && (length === mark.length || length === 3)) return end - mark.length;
    at = end - 1;
  }
  return -2;
}

function readLink(source: string, open: number): { label: string; to: string; end: number } | null {
  let depth = 0;
  let close = -1;
  for (let at = open; at < Math.min(source.length, open + 1000); at++) {
    const char = source[at];
    if (char === "\\") at++;
    else if (char === "[") depth++;
    else if (char === "]" && --depth === 0) {
      close = at;
      break;
    }
  }
  if (close < 0 || source[close + 1] !== "(") return null;
  const rest = source.slice(close + 2, close + 2 + 4096);
  const inside = /^\s*(?:<([^<>\n]*)>|((?:[^\s()\\]|\\.|\((?:[^\s()\\]|\\.)*\))+))(?:\s+(?:"[^"]*"|'[^']*'))?\s*\)/.exec(rest);
  if (!inside) return null;
  return {
    label: source.slice(open + 1, close),
    to: inside[1] ?? inside[2] ?? "",
    end: close + 2 + inside[0].length,
  };
}

function trimUrl(url: string): string {
  for (;;) {
    const last = url.at(-1)!;
    const unbalanced = last === ")" && url.split(")").length > url.split("(").length;
    if (!/[.,;:!?'*_~\]]/.test(last) && !unbalanced) return url;
    url = url.slice(0, -1);
  }
}

export function target(address: string): Target | null {
  const clean = address.replace(/[\u0000- \u007f]/g, "");
  if (/^(?:https?:\/\/|mailto:)/i.test(clean)) {
    try {
      return { url: new URL(clean).href };
    } catch {
      return null;
    }
  }
  if (!clean || /^[^/?#.]*:/.test(clean) || /^[^/]*:(?!\d+(?::\d+)?$)/.test(clean) || /^(?:\/\/|#|\\\\)/.test(clean)) return null;
  return { path: clean };
}
