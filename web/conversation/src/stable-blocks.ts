import type { Md } from "./markdown.ts";

const MARKS_ONLY = /^[\s#*_~`-]*$/;
const NUMBER_ONLY = /^\s*\d{1,9}$/;

export function settledIn(blocks: Md[], source: string): number {
  const last = blocks.at(-1);
  const before = blocks.at(-2);
  if (!last) return 0;
  const isUnderIt = before && last.line === before.line + before.raw.split("\n").length;
  const isOneLine = !source.slice(offsetOf(source, last.line)).includes("\n");
  const mayJoin =
    isOneLine &&
    ((before?.is === "list" && NUMBER_ONLY.test(last.raw)) ||
      (isUnderIt && (before.is === "table" || (/^(?:p|list|quote)$/.test(before.is) && (last.is === "code" || MARKS_ONLY.test(last.raw))))));
  return blocks.length - (mayJoin ? 2 : 1);
}

export function offsetOf(source: string, line: number): number {
  let at = 0;
  for (let i = 0; i < line; i++) at = source.indexOf("\n", at) + 1;
  return at;
}
