export type LineOf = "at" | "add" | "del" | "";

export interface DiffLine {
  text: string;
  is: LineOf;
  changed?: [number, number][];
}

const MAX_INTRALINE_CHARS = 2000;
const MAX_INTRALINE_BLOCK = 64;
const TOKEN = /[\p{L}\p{N}_]+|\s+|[^\s\p{L}\p{N}_]/gu;

interface Piece {
  start: number;
  end: number;
  text: string;
}

function tokenize(text: string): Piece[] {
  const out: Piece[] = [];
  for (const match of text.matchAll(TOKEN)) {
    const start = match.index;
    const value = match[0];
    out.push({ start, end: start + value.length, text: value });
  }
  return out;
}

function pushRange(ranges: [number, number][], start: number, end: number) {
  const last = ranges.at(-1);
  if (last && last[1] === start) last[1] = end;
  else ranges.push([start, end]);
}

function intraline(oldLine: string, newLine: string): [[number, number][], [number, number][]] {
  const oldBody = oldLine.slice(1);
  const newBody = newLine.slice(1);
  if (!oldBody || !newBody || oldBody === newBody || oldBody.length > MAX_INTRALINE_CHARS || newBody.length > MAX_INTRALINE_CHARS) {
    return [[], []];
  }
  const a = tokenize(oldBody);
  const b = tokenize(newBody);
  if (a.length * b.length > 60_000) return [[], []];

  const rows = a.length + 1;
  const cols = b.length + 1;
  const dp = new Uint16Array(rows * cols);
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      dp[i * cols + j] =
        a[i]!.text === b[j]!.text
          ? dp[(i + 1) * cols + (j + 1)]! + 1
          : Math.max(dp[(i + 1) * cols + j]!, dp[i * cols + (j + 1)]!);
    }
  }

  let i = 0;
  let j = 0;
  let equal = 0;
  const oldRanges: [number, number][] = [];
  const newRanges: [number, number][] = [];
  while (i < a.length && j < b.length) {
    if (a[i]!.text === b[j]!.text) {
      equal += a[i]!.text.length;
      i++;
      j++;
    } else if (dp[(i + 1) * cols + j]! >= dp[i * cols + (j + 1)]!) {
      pushRange(oldRanges, a[i]!.start + 1, a[i]!.end + 1);
      i++;
    } else {
      pushRange(newRanges, b[j]!.start + 1, b[j]!.end + 1);
      j++;
    }
  }
  while (i < a.length) {
    pushRange(oldRanges, a[i]!.start + 1, a[i]!.end + 1);
    i++;
  }
  while (j < b.length) {
    pushRange(newRanges, b[j]!.start + 1, b[j]!.end + 1);
    j++;
  }
  if (equal === 0 || equal * 20 < (oldBody.length + newBody.length) * 3) return [[], []];
  return [oldRanges, newRanges];
}

export function linesOf(text: string): DiffLine[] {
  const lines = text.split("\n");
  const namesFiles = (i: number) => /^--- /.test(lines[i] ?? "") && /^\+\+\+ /.test(lines[i + 1] ?? "");
  const parsed: DiffLine[] = lines.map((line, i) => ({
    text: line,
    is: /^(?:@@|diff |index )/.test(line) || namesFiles(i) || namesFiles(i - 1) ? "at" : line[0] === "+" ? "add" : line[0] === "-" ? "del" : "",
  }));

  let at = 0;
  while (at < parsed.length) {
    if (parsed[at]!.is !== "del") {
      at++;
      continue;
    }
    const delStart = at;
    while (at < parsed.length && parsed[at]!.is === "del") at++;
    const delEnd = at;
    const addStart = at;
    while (at < parsed.length && parsed[at]!.is === "add") at++;
    const addEnd = at;
    const delLen = delEnd - delStart;
    const addLen = addEnd - addStart;
    if (!addLen || delLen > MAX_INTRALINE_BLOCK || addLen > MAX_INTRALINE_BLOCK) continue;
    for (let pair = 0; pair < Math.min(delLen, addLen); pair++) {
      const [oldRanges, newRanges] = intraline(parsed[delStart + pair]!.text, parsed[addStart + pair]!.text);
      if (oldRanges.length) parsed[delStart + pair]!.changed = oldRanges;
      if (newRanges.length) parsed[addStart + pair]!.changed = newRanges;
    }
  }

  return parsed;
}
