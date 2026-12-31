import type { Event, EventKind, Sender, Step, Usage } from "../src/proto.ts";
import { Turns } from "../src/turns.ts";
import type { Part } from "../src/formatters.ts";

export const MINUTE = 60_000;
export const usage: Usage = { input: 0, output: 0, cache_read: 0, cache_write: 0 };
export const started: EventKind = { kind: "turn_started" };
export const finished: Extract<EventKind, { kind: "turn_finished" }> = { kind: "turn_finished", outcome: "finished", usage };
export const hadNothing: EventKind = { ...finished, nothing_for_you: true };
export const interrupted: Extract<EventKind, { kind: "turn_finished" }> = { kind: "turn_finished", outcome: "interrupted", usage };
export const failed: EventKind = { kind: "turn_finished", outcome: "failed", error: "No.", usage };

const text = (said: string) => [{ type: "text", text: said } as const];
export const you = (id: string, said = "Do it", more: { queued?: boolean; device?: string | null; from?: Sender } = {}): EventKind => ({ kind: "user_message", id, content: text(said), device: "laptop", ...more });
export const queued = (id: string, said?: string) => you(id, said, { queued: true });
export const delivered = (...messages: string[]): EventKind => ({ kind: "delivered", messages });
export const said = (id: string, what = "hi"): EventKind => ({ kind: "agent_message", id, content: text(what) });
export const replied = (id: string, what = "Done."): EventKind => ({ kind: "replied", id, content: text(what) });
export const step = (id: string, action: Step["action"], subject: string, more: Partial<Step> = {}): EventKind => ({ kind: "step", id, action, subject, status: "done", ...more });

export const log = (...kinds: EventKind[]) => kinds.map((kind, i): Event => ({ seq: i + 1, at_ms: i * MINUTE, ...kind }));

export function reduced(events: Event[], inSpace = false): Turns {
  const turns = new Turns(inSpace);
  for (const event of events) turns.apply(event);
  return turns;
}

export const turnsOf = (...kinds: EventKind[]) => reduced(log(...kinds));

export const words = (parts: Part[]) =>
  parts.map((part) => {
    if (typeof part === "string") return part;
    if ("code" in part) return `\`${part.code}\`${part.end ?? ""}`;
    if ("added" in part) return `+${part.added}`;
    if ("removed" in part) return `−${part.removed}`;
    return part.said;
  }).join("");
