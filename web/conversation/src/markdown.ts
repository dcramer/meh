import type { MermaidSurface } from "./mermaid/signature.ts";
import type { Id } from "./proto.ts";

export type Inline =
  | { is: "text"; text: string }
  | { is: "code"; text: string }
  | { is: "strong" | "em" | "del" | "kbd" | "sub" | "sup"; of: Inline[] }
  | { is: "link"; to: Target; of: Inline[] }
  | { is: "break" };

export type Target = { url: string } | { path: string } | { thread: Id };

export type Md = { raw: string; line: number } & (
  | { is: "p"; of: Inline[] }
  | { is: "heading"; level: number; of: Inline[] }
  | { is: "code"; lang: string; title?: string; text: string; closed: boolean }
  | { is: "quote"; of: Md[] }
  | { is: "fold"; head: Inline[]; open: boolean; of: Md[] }
  | { is: "list"; start: number | null; items: { done: boolean | null; of: Md[] }[] }
  | { is: "table"; align: Align[]; head: Inline[][]; rows: Inline[][][] }
  | { is: "rule" }
);

export type Align = "left" | "center" | "right" | null;

export interface Options {
  plain?: boolean;
  linkFiles?: boolean;
  linkCodePaths?: boolean;
  sourceLines?: boolean;
  surface?: MermaidSurface;
}

const DEEPEST = 12;

const FENCE = /^ {0,3}(`{3,}|~{3,})([^`]*)$/;
const HEADING = /^ {0,3}(#{1,6})(?:\s+(.*?))?(?:\s+#+)?\s*$/;
const RULE = /^ {0,3}(?:(?:-\s*){3,}|(?:\*\s*){3,}|(?:_\s*){3,})$/;
const ITEM = /^(\s*)([-*+]|\d{1,9}[.)])(?:(\s+)(.*))?$/;
const ITEM_MARKS = /^(?:\s*(?:[-*+]|\d{1,9}[.)])\s+)+/;
const QUOTE = /^ {0,3}> ?/;
const CALLOUT = /^\s*\[!(note|tip|important|warning|caution)\][-+]?\s*(.*)$/i;
const FOLD = /^ {0,3}<details(?:\s[^<>]*)?>/i;
const FOLD_MARKS = /<(\/?)details(?:\s[^<>]*)?>/gi;
const SUMMARY = /^\s*<summary(?:\s[^<>]*)?>([\s\S]*?)<\/summary>/i;
const DIVIDER = /^\|?\s*:?-+:?\s*(?:\|\s*:?-+:?\s*)*\|?$/;

export function parse(source: string, options: Options = {}): Md[] {
  return blocks(source.replace(/\r\n?/g, "\n").split("\n"), options, 0);
}

function blocks(lines: string[], options: Options, depth: number): Md[] {
  const out: Md[] = [];
  const plain = options.plain ?? false;
  let i = 0;
  let isCommentOpen = false;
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
      const end = fenceEnd(lines, i, fence[1]!);
      const closed = end < lines.length;
      const margin = new RegExp(`^ {0,${indentOf(line)}}`);
      const text = lines.slice(i + 1, end).map((l) => l.replace(margin, ""));
      i = end + 1;
      const { lang, title } = fenceInfo(fence[2]!);
      out.push({ raw: raw(from), line: from, is: "code", lang, ...(title ? { title } : {}), text: text.join("\n"), closed });
      continue;
    }

    if (!plain && !isCommentOpen && /^ {0,3}<!--/.test(line)) {
      let end = i;
      while (end < lines.length && !lines[end]!.includes("-->")) end++;
      isCommentOpen = end === lines.length;
      if (!isCommentOpen && /-->\s*$/.test(lines[end]!)) {
        i = end + 1;
        continue;
      }
    }

    if (!plain && depth < DEEPEST) {
      if (FOLD.test(line)) {
        out.push(fold());
        continue;
      }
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
        let close: RegExp | null = null;
        let isInWords = false;
        let isInTable = false;
        while (i < lines.length && (QUOTE.test(lines[i]!) || (isInWords && lines[i]!.trim() && !startsBlock(lines, i)))) {
          const said = lines[i++]!.replace(QUOTE, "");
          inner.push(said);
          const bare = said.replace(ITEM_MARKS, "").trimStart();
          const mark = FENCE.exec(bare)?.[1];
          isInTable = said.includes("|") && (isInTable || (inner.length > 1 && isTable(inner, inner.length - 2)));
          isInWords = !close && !mark && !isInTable && !!said.trim() && !HEADING.test(said) && !RULE.test(said);
          if (close?.test(bare)) close = null;
          else if (!close && mark) close = closing(mark);
        }
        const callout = CALLOUT.exec(inner[0]!);
        const of = blocks(callout ? inner.slice(1) : inner, options, depth + 1);
        if (callout) {
          const [first, kind, title] = callout;
          const name: Inline[] = title ? inline(title, options) : [{ is: "text", text: kind![0]!.toUpperCase() + kind!.slice(1).toLowerCase() }];
          of.unshift({ raw: first, line: 0, is: "p", of: [{ is: "strong", of: name }] });
        }
        out.push({ raw: raw(from), line: from, is: "quote", of });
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

  function fold(): Md {
    const from = i;
    const [opening] = FOLD.exec(lines[from]!)!;
    const { end, inside } = foldFrom(lines, from, opening.length);
    i = end + 1;
    const summary = SUMMARY.exec(inside);
    const head = summary ? inline(summary[1]!.trim(), options).flatMap(unlinked) : [];
    return {
      raw: raw(from),
      line: from,
      is: "fold",
      head: head.length ? head : [{ is: "text", text: "Details" }],
      open: /\sopen\b/i.test(opening),
      of: blocks(inside.slice(summary?.[0].length ?? 0).split("\n"), options, depth + 1),
    };
  }

  function list(): Md {
    const from = i;
    const first = ITEM.exec(lines[i]!)!;
    const outer = indentOf(first[1]!);
    const ordered = /\d/.test(first[2]!);
    const items: { done: boolean | null; of: Md[] }[] = [];

    while (i < lines.length) {
      const item = ITEM.exec(lines[i]!);
      const before = item ? indentOf(item[1]!) : 0;
      if (!item || before > outer + 1 || before < outer || /\d/.test(item[2]!) !== ordered) break;
      if (RULE.test(lines[i]!)) break;
      const indent = before + item[2]!.length + Math.min(item[3]?.length ?? 1, 4);
      const nearest = Math.min(indent, outer + 2);
      const inner: string[] = [];
      let margin = indent;
      let close: RegExp | null = null;
      const take = (line: string) => {
        const inside = outdented(line, margin);
        inner.push(inside);
        const mark = close ? undefined : FENCE.exec(inside)?.[1];
        if (mark) [close, margin] = [closing(mark), Math.min(indentOf(line), indent)];
        else if (close?.test(inside)) [close, margin] = [null, indent];
      };
      const text = item[4] ?? "";
      const task = /^\[([ xX])\]\s+/.exec(text);
      take(" ".repeat(indent) + text.slice(task?.[0].length ?? 0));
      i++;
      while (i < lines.length) {
        const next = lines[i]!;
        if (!next.trim()) {
          let after = i + 1;
          while (after < lines.length && !lines[after]!.trim()) after++;
          if (after === lines.length || indentOf(lines[after]!) < (after - i > 2 ? margin : nearest)) break;
          while (i < after) take(lines[i++]!);
          continue;
        }
        if (indentOf(next) >= nearest) {
          take(next);
        } else if (!ITEM.test(next) && !startsBlock(lines, i) && lines[i - 1]!.trim()) {
          inner.push(next.trimStart());
        } else {
          break;
        }
        i++;
      }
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
      const row = cellsFor(lines[i++]!, head.length);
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
    FOLD.test(line) ||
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

function cellsFor(line: string, columns: number): string[] {
  const row = cells(line);
  if (row.length <= columns) return row;
  const whole = cells(line.replace(/(`+)(?!`).*?(?<!`)\1(?!`)/g, (code) => code.replace(/(?<!\\)\|/g, "\\|")));
  return whole.length === columns ? whole : row;
}

const closing = (mark: string) => new RegExp(`^ {0,3}${mark[0]}{${mark.length},}\\s*$`);

function fenceEnd(lines: string[], from: number, mark: string): number {
  const close = closing(mark);
  let end = from + 1;
  while (end < lines.length && !close.test(lines[end]!)) end++;
  return end;
}

function foldFrom(lines: string[], from: number, start: number): { end: number; inside: string } {
  let depth = 0;
  for (let end = from; end < lines.length; end++) {
    const line = lines[end]!;
    const fence = FENCE.exec(line);
    if (fence) {
      end = fenceEnd(lines, end, fence[1]!);
      continue;
    }
    const withoutCode = line.replace(/`[^`]*`/g, (code) => " ".repeat(code.length));
    for (const mark of withoutCode.matchAll(FOLD_MARKS)) {
      depth += mark[1] ? -1 : 1;
      if (depth) continue;
      const last = line.slice(0, mark.index) + line.slice(mark.index + mark[0].length);
      return { end, inside: [...lines.slice(from, end), last].join("\n").slice(start) };
    }
  }
  return { end: lines.length, inside: lines.slice(from).join("\n").slice(start) };
}

const TAB = 4;

function indentOf(line: string): number {
  let width = 0;
  for (const char of line) {
    if (char === "\t") width += TAB - (width % TAB);
    else if (/\s/.test(char)) width++;
    else return width;
  }
  return width;
}

function outdented(line: string, by: number): string {
  let width = 0;
  let at = 0;
  while (width < by && /\s/.test(line[at] ?? "x")) width += line[at++] === "\t" ? TAB - (width % TAB) : 1;
  return " ".repeat(Math.max(0, width - by)) + line.slice(at);
}

const WINDOWS_PATH = /^(?:[a-z]:[\\/]|\\\\wsl(?:\.localhost|\$)\\)/i;

const ESCAPABLE = /[!-/:-@[-`{-~]/;
const WORD = /[\p{L}\p{N}_]/u;
const THREAD_LINK = /^meh:\/\/thread\/([0-7][0-9A-HJKMNP-TV-Z]{25})\/?$/;
const WITHOUT_SPACES = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}]/u;
const ENDS_WORDS = /[,.;:!?)\]}]/;
const ENDS_WORDS_WITHOUT_SPACES = /[、，。；：！？）】」』]/;

const BREAK = /^<br\s*\/?>[ \t]*\n?/i;
const TAG = /^<(b|strong|i|em|s|del|code|kbd|sub|sup)>/;
const TAGS = { b: "strong", strong: "strong", i: "em", em: "em", s: "del", del: "del", kbd: "kbd", sub: "sub", sup: "sup" } as const;
const ENTITY = /^&(?:#(\d{1,7})|#x([\da-f]{1,6})|([a-z]{2,8}));/i;
const ENTITIES: Record<string, string> = {
  amp: "&", lt: "<", gt: ">", quot: "\"", apos: "'", nbsp: "\u00a0", ndash: "–", mdash: "—", hellip: "…", middot: "·", bull: "•",
  lsquo: "‘", rsquo: "’", ldquo: "“", rdquo: "”", larr: "←", rarr: "→", uarr: "↑", darr: "↓", harr: "↔", times: "×", divide: "÷",
  plusmn: "±", ne: "≠", le: "≤", ge: "≥", asymp: "≈", deg: "°", micro: "µ", check: "✓", cross: "✗", copy: "©", reg: "®", trade: "™",
};

function character([, decimal, hex, name]: RegExpExecArray): string | null {
  if (name) return Object.hasOwn(ENTITIES, name) ? ENTITIES[name]! : null;
  const code = decimal ? parseInt(decimal, 10) : parseInt(hex!, 16);
  const isLetter = code >= 0x20 && code <= 0x10ffff && !(code >= 0x7f && code < 0xa0) && !(code >= 0xd800 && code < 0xe000);
  return isLetter ? String.fromCodePoint(code) : null;
}

function decoded(text: string): string {
  return text.replace(/&[^&;\s]{2,8};/g, (entity) => {
    const found = ENTITY.exec(entity);
    return (found && character(found)) ?? entity;
  });
}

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
        const clean = /^ .*[^ ].* $/.test(code) ? code.slice(1, -1) : code;
        const path = !plain && options.linkCodePaths && options.linkFiles !== false ? bareFilePath(clean) : null;
        push(path ? { is: "link", to: { path }, of: [{ is: "code", text: clean }] } : { is: "code", text: clean });
        i = end + run.length;
      }
      continue;
    }

    if (/[hm]/i.test(char) && !WORD.test(source[i - 1] ?? " ")) {
      const found = /^(?:https?|meh):\/\/[^\s<>"`]+/i.exec(source.slice(i, i + 2048));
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

    if (char === "&") {
      const entity = ENTITY.exec(source.slice(i, i + 12));
      const said = entity && character(entity);
      if (said) {
        text += said;
        i += entity[0].length;
        continue;
      }
    }

    if (char === "<") {
      const start = source.slice(i, i + 16);
      const line = BREAK.exec(start);
      if (line) {
        text = text.trimEnd();
        push({ is: "break" });
        i += line[0].length;
        continue;
      }
      const comment = start.startsWith("<!--") && !absent.has("-->") ? source.indexOf("-->", i) : -1;
      if (comment >= 0) {
        i = comment + 3;
        continue;
      }
      if (start.startsWith("<!--")) absent.add("-->");
      const tag = TAG.exec(start);
      const close = tag ? `</${tag[1]}>` : "";
      const end = !tag || absent.has(close) ? -1 : source.indexOf(close, i);
      if (tag && end >= 0) {
        const inner = source.slice(i + tag[0].length, end);
        const name = tag[1] as keyof typeof TAGS | "code";
        push(name === "code" ? { is: "code", text: decoded(inner) } : { is: TAGS[name], of: inline(inner, options, depth + 1) });
        i = end + close.length;
        continue;
      }
      if (tag) absent.add(close);
      const auto = /^<((?:https?:\/\/|meh:\/\/|mailto:)[^\s<>]+)>/i.exec(source.slice(i, i + 2048));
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
        const to = target(decoded(link.to));
        const label = inline(link.label, { ...options, linkCodePaths: false }, depth + 1).flatMap(unlinked);
        if (to && (!("path" in to) || options.linkFiles !== false)) {
          push({ is: "link", to, of: label.length ? label : [{ is: "text", text: link.to }] });
        } else if (to || link.to.startsWith("#")) {
          if (label.length) label.forEach(push);
          else if (to) push({ is: "text", text: link.to });
        } else {
          push({ is: "text", text: source.slice(i, link.end) });
        }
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
  if (node.is === "link") return node.of.flatMap(unlinked);
  if ("of" in node) return [{ ...node, of: node.of.flatMap(unlinked) }];
  return [node];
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
  const isInWord = WORD.test(source[i - 1] ?? " ");
  const ends = WITHOUT_SPACES.test(source[i - 1] ?? "") ? ENDS_WORDS_WITHOUT_SPACES : ENDS_WORDS;
  return !isInWord || (mark[0] !== "_" && !ends.test(after));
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
  const thread = THREAD_LINK.exec(clean)?.[1];
  if (thread) return { thread };
  if (/^file:/i.test(clean)) {
    const path = filePath(address);
    return path ? { path } : null;
  }
  const isElsewhere = /^[^/?#.]*:/.test(clean) || /^[^/]*:(?!\d+(?:[:-]\d+)*$)/.test(clean) || /^(?:\/\/|#|\\\\)/.test(clean);
  if (!clean || (isElsewhere && !WINDOWS_PATH.test(clean))) return null;
  return { path: unescaped(address).replace(/[\u0000-\u001f\u007f]/g, "").trim() };
}

function filePath(address: string): string | null {
  const match = /^file:\/\/(?:localhost)?(\/.*)$/i.exec(address.trim());
  if (!match) return null;
  const decoded = unescaped(match[1]!).replace(/[\u0000-\u001f\u007f]/g, "").trim();
  const path = /^\/[a-z]:\//i.test(decoded) ? decoded.slice(1) : decoded;
  if (!path || path === "/" || /^\/[\\/]/.test(path)) return null;
  return path;
}

function unescaped(path: string): string {
  try {
    return decodeURIComponent(path);
  } catch {
    return path;
  }
}

function fenceInfo(info: string): { lang: string; title?: string } {
  const trimmed = info.trim();
  if (!trimmed) return { lang: "" };
  const space = trimmed.search(/\s/);
  if (space < 0) return { lang: trimmed };
  const lang = trimmed.slice(0, space);
  let rest = trimmed.slice(space + 1).trim();
  const titled = /^(?:title|file|filename)=(?:"([^"]+)"|'([^']+)'|(\S+))/i.exec(rest);
  if (titled) rest = titled[1] ?? titled[2] ?? titled[3] ?? "";
  else rest = rest.split(/\s/)[0] ?? "";
  return rest ? { lang, title: rest } : { lang };
}

const CODE_PATH_EXT =
  /\.(?:rs|ts|tsx|mts|cts|js|jsx|mjs|cjs|py|pyi|swift|kt|kts|java|go|c|h|cc|cpp|cxx|hpp|m|mm|rb|php|cs|zig|lua|sh|bash|zsh|fish|sql|css|scss|less|html|htm|xml|svg|json|jsonc|ya?ml|toml|md|mdx|mmd|mermaid|txt|env|lock|gradle|plist|proto|graphql|gql|tf|dockerfile|mk)$/i;
const CODE_PATH_LINE = /(?::\d+(?:[:-]\d+)*|#L\d+(?:-L?\d+)?)$/;

function bareFilePath(text: string): string | null {
  if (!text || text.length > 240 || /[\s<>()[\]{}"'`*?=@|;&!]/.test(text)) return null;
  if (text.includes("::") || text.includes("://") || text.startsWith("-") || text.startsWith("//")) return null;
  const bare = text.replace(CODE_PATH_LINE, "");
  const hasLine = bare.length !== text.length;
  if (!bare || bare.endsWith("/") || !CODE_PATH_EXT.test(bare)) return null;
  if (!bare.includes("/") && !hasLine) return null;
  const to = target(text);
  return to && "path" in to ? to.path : null;
}
