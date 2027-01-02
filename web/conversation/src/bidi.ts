import type { Inline, Md } from "./markdown.ts";

export type Way = "ltr" | "rtl";

const LETTER = /\p{L}/u;
const RIGHT_TO_LEFT = /[\p{Script=Hebrew}\p{Script=Arabic}\p{Script=Syriac}\p{Script=Thaana}\p{Script=Nko}]/u;

export function wayOf(said: Md | Inline[]): Way | null {
  if (Array.isArray(said)) return first(said, wayOfInline);
  switch (said.is) {
    case "p":
    case "heading":
      return wayOf(said.of);
    case "code":
      return "ltr";
    case "quote":
      return first(said.of, wayOfWords);
    case "list":
      return first(said.items, (item) => first(item.of, wayOfWords));
    case "table":
      return first([said.head, ...said.rows].flat(), wayOf);
    case "fold":
    case "rule":
      return null;
  }
}

const wayOfWords = (block: Md) => (block.is === "code" ? null : wayOf(block));

function wayOfInline(node: Inline): Way | null {
  switch (node.is) {
    case "text": {
      const letter = LETTER.exec(node.text)?.[0];
      return letter ? (RIGHT_TO_LEFT.test(letter) ? "rtl" : "ltr") : null;
    }
    case "code":
    case "break":
      return null;
    case "link": {
      const [label] = node.of;
      return label?.is === "text" && /^(?:https?:\/\/|meh:\/\/|mailto:)/i.test(label.text) ? null : wayOf(node.of);
    }
    default:
      return wayOf(node.of);
  }
}

function first<T>(all: T[], way: (one: T) => Way | null): Way | null {
  for (const one of all) {
    const found = way(one);
    if (found) return found;
  }
  return null;
}
