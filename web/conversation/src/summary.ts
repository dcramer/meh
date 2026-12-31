import { type Item, type Stretch, type Turn, lead, stretches } from "./items.ts";
import type { ConversationView } from "./proto.ts";

export function presentation(turn: Turn, view: ConversationView = "transcript"): { lead: Item[]; stretches: Stretch[] } {
  const options = view === "summary" ? { compact: true } : undefined;
  return { lead: lead(turn, options), stretches: stretches(turn, options) };
}
