import { isShort } from "./formatters.ts";
import { type Answer, type Item, type ItemOf, textsOf } from "./items.ts";
import { type Inline, parse } from "./markdown.ts";

const LONGEST_NOTE = 400;
const QUESTION = /[?？](?=\s|$|["'”’)*_])/;

type Said = ItemOf<"said">;

const isProse = (item: Item): item is Answer => (item.is === "said" && !item.live) || item.is === "reply";
const isShortProse = ({ content }: Answer) => isShort(textsOf(content).join("\n\n"));

export function closingWords(items: Item[]): Set<Item> {
  const prose = items.filter(isProse);
  const last = prose.at(-1);
  if (!last) return new Set();
  const before = prose.at(-2);
  return new Set(before && last.is === "said" && isShortProse(last) && !isShortProse(before) ? [before, last] : [last]);
}

const judged = new WeakMap<Item, { rev: number; isNote: boolean }>();

function isProgressNote(item: Said): boolean {
  const known = judged.get(item);
  if (known?.rev === item.rev) return known.isNote;
  const isNote = readsAsProgress(item);
  judged.set(item, { rev: item.rev, isNote });
  return isNote;
}

function readsAsProgress({ content }: Said): boolean {
  if (content.some(({ block }) => block.type !== "text")) return false;
  const text = textsOf(content).join("\n\n").trim();
  if (text.length > LONGEST_NOTE || QUESTION.test(text)) return false;
  return parse(text).every((block) => block.is === "p" && !hasLink(block.of));
}

const hasLink = (inlines: Inline[]): boolean => inlines.some((inline) => inline.is === "link" || ("of" in inline && hasLink(inline.of)));

export function progressNotes(items: Item[], isOver: boolean): Set<Item> {
  const closing = closingWords(isOver ? items : []);
  return new Set(items.filter((item) => item.is === "said" && !item.live && !closing.has(item) && isProgressNote(item)));
}
