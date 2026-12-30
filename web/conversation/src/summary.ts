import { isShort } from "./formatters.ts";
import { type Answer, type Item, type Stretch, type Turn, lead, stretches, textsOf } from "./items.ts";
import type { ConversationView } from "./proto.ts";

export function summaryPromoted(items: Item[]): Set<Item> {
  const prose = items.filter((item): item is Answer => (item.is === "said" && !item.live) || item.is === "reply");
  const last = prose.at(-1);
  if (!last) return new Set();
  const promoted = new Set<Item>([last]);
  const prev = prose.at(-2);
  if (last.is === "said" && isShort(textsOf(last.content).join("\n\n")) && prev && !isShort(textsOf(prev.content).join("\n\n"))) {
    promoted.add(prev);
  }
  return promoted;
}

export function presentation(turn: Turn, view: ConversationView = "transcript"): { lead: Item[]; stretches: Stretch[] } {
  const options = view === "summary" ? { compact: true, promote: summaryPromoted } : undefined;
  return { lead: lead(turn, options), stretches: stretches(turn, options) };
}
