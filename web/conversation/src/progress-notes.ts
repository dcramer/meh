import { isShort } from "./formatters.ts";
import { type Answer, type Item, type ItemOf, textsOf } from "./items.ts";
import { type Inline, parse } from "./markdown.ts";

const LONGEST_NOTE = 400;
const MOST_MESSAGES_TO_REPLY = 4;
const LETTERS_TO_MATCH = 5;
const HAS_NO_LONG_WORDS = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\p{Script=Thai}\p{Script=Lao}\p{Script=Khmer}\p{Script=Myanmar}]/u;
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

type Words = { rev: number; canMatch: boolean; stems: Set<string> };
const read = new WeakMap<Item, Words>();

function wordsOf(item: Answer | ItemOf<"message">): Words {
  const known = read.get(item);
  if (known?.rev === item.rev) return known;
  const text = textsOf(item.content).join(" ").toLowerCase();
  const long = (text.match(/[\p{L}\p{M}\p{N}]+/gu) ?? []).filter((word) => word.length >= LETTERS_TO_MATCH);
  const words = { rev: item.rev, canMatch: !HAS_NO_LONG_WORDS.test(text), stems: new Set(long.map((word) => word.slice(0, LETTERS_TO_MATCH))) };
  read.set(item, words);
  return words;
}

function mayAnswer(item: Answer, message: ItemOf<"message">): boolean {
  const { canMatch, stems } = wordsOf(message);
  return !canMatch || [...wordsOf(item).stems].some((stem) => stems.has(stem));
}

const possibleReplies = (items: Item[], written: ItemOf<"message">[]): Set<Item> =>
  new Set(written.length ? items.filter(isProse).filter((item, at) => at < MOST_MESSAGES_TO_REPLY || written.some((message) => mayAnswer(item, message))) : []);

export function progressNotes(items: Item[], isOver: boolean, written: ItemOf<"message">[]): Set<Item> {
  const closing = closingWords(isOver ? items : []);
  const replies = possibleReplies(items, written);
  return new Set(items.filter((item) => item.is === "said" && !item.live && !closing.has(item) && !replies.has(item) && isProgressNote(item)));
}
