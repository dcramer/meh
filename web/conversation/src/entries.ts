import type { BlockRef } from "./bridge.ts";
import type { Block, Event, Id, ModelChoice, PullRequest, Step } from "./proto.ts";

/** One thing in the conversation. `rev` changes exactly when it must be drawn again. */
export type Entry = { key: string; rev: string; at: number } & (
  | { is: "message"; from: "you" | "thread" | "agent"; content: Placed[]; timed: boolean }
  | { is: "steps"; helper: string | null; steps: PlacedStep[]; active: boolean }
  | { is: "card"; placed: Placed; by: Step | string }
  | { is: "question"; id: Id; question: string; choices: string[]; pick: number | null }
  | { is: "answered"; question: string; choices: string[]; answer: Answer | null }
  | { is: "subthread"; thread: Id; title: string; summary: string | null }
  | { is: "pause"; window: string; until: number; auto: boolean; resumed: number | null; over: boolean }
  /** `open`: it's the latest news, and nobody has started on it. */
  | { is: "pr"; pr: PullRequest; note: string; seq: number; open: boolean }
  | { is: "model"; choice: ModelChoice }
  | { is: "note"; text: string }
  | { is: "stopped" }
  | { is: "failed"; error: string }
);

export type Placed = { block: Block; ref: BlockRef };
export type PlacedStep = Step & { seq: number };
export type Answer = { text: string; device: Id; at: number };

type Of<K extends Entry["is"]> = Extract<Entry, { is: K }>;

/** Everything except plain text and JSON is lifted out of its step (TC2). */
export function standsAlone(block: Block): boolean {
  return block.type !== "text" && block.type !== "structured";
}

/** Agent messages show their time only when the clock has moved on since the last one shown. */
const QUIET_MS = 5 * 60_000;

/** Why, after "Archived". */
const ARCHIVED: Record<string, string> = {
  merged: ", because its pull request was merged",
  closed: ", because its pull request was closed",
  empty: ", because there was nothing to keep in it",
  with_parent: ", along with the thread that started it",
};

export function build(events: readonly Event[]): Entry[] {
  const entries: Entry[] = [];
  const steps = new Map<string, { group: Of<"steps">; at: number }>();
  const questions = new Map<Id, Of<"question">>();
  const subthreads = new Map<Id, Of<"subthread">>();
  /** Step groups still taking steps, by helper. Anything else that shows closes them. */
  let groups = new Map<string | null, Of<"steps">>();
  let pause: Of<"pause"> | null = null;
  let pr: Of<"pr"> | null = null;
  let shownAt = -Infinity;
  let running = false;

  const push = <E extends Entry>(entry: E): E => {
    groups = new Map();
    entries.push(entry);
    return entry;
  };
  const place = (content: Block[], seq: number): Placed[] =>
    content.map((block, index) => ({ block, ref: { seq, index } }));

  for (const event of events) {
    const { seq, at_ms: at } = event;
    const base = { key: String(seq), rev: String(seq), at };
    switch (event.kind) {
      case "user_message": {
        if (!running) drop(seq);
        const from = event.device === null ? "thread" : "you";
        push({ ...base, key: event.id, is: "message", from, content: place(event.content, seq), timed: true });
        shownAt = at;
        break;
      }
      case "agent_message": {
        const timed = at - shownAt >= QUIET_MS;
        if (timed) shownAt = at;
        push({ ...base, key: event.id, is: "message", from: "agent", content: place(event.content, seq), timed });
        break;
      }
      case "step": {
        const step: PlacedStep = { ...event, seq };
        const known = steps.get(event.id);
        if (known) {
          known.group.steps[known.at] = step;
          known.group.rev = String(seq);
          break;
        }
        const helper = event.helper ?? null;
        let group = groups.get(helper);
        if (!group) {
          group = { ...base, is: "steps", helper, steps: [], active: true };
          entries.push(group);
          groups.set(helper, group);
        }
        group.rev = String(seq);
        steps.set(event.id, { group, at: group.steps.push(step) - 1 });
        break;
      }
      case "shown":
        for (const placed of place(event.content, seq)) {
          push({ ...base, key: `${seq}/${placed.ref.index}`, is: "card", placed, by: event.by });
        }
        break;
      case "note":
        push({ ...base, is: "note", text: event.text });
        break;
      case "asked": {
        const { id, question, choices, pick } = event;
        drop(seq);
        questions.set(id, push({ ...base, key: id, is: "question", id, question, choices, pick }));
        shownAt = at;
        break;
      }
      case "answered": {
        const asked = questions.get(event.id);
        if (asked) fold(asked, { text: event.answer, device: event.device, at }, seq);
        break;
      }
      case "subthread_started": {
        const { thread, title } = event;
        subthreads.set(thread, push({ ...base, is: "subthread", thread, title, summary: null }));
        break;
      }
      case "subthread_finished": {
        const line = subthreads.get(event.thread);
        if (line) {
          line.summary = event.summary;
          line.rev = String(seq);
        }
        break;
      }
      case "model_changed": {
        // A model and then its effort is one switch.
        const last = entries.at(-1);
        if (last?.is === "model") Object.assign(last, { choice: event.choice, rev: String(seq) });
        else push({ ...base, is: "model", choice: event.choice });
        break;
      }
      case "paused": {
        const { window, until_ms: until, auto_resume: auto } = event;
        running = false;
        // "Don't resume" is a second event about the same pause.
        if (pause && !pause.over) {
          Object.assign(pause, { until, auto, window: window || pause.window, rev: String(seq) });
        } else {
          pause = push({ ...base, is: "pause", window, until, auto, resumed: null, over: false });
        }
        break;
      }
      case "resumed":
      case "turn_started":
        if (event.kind === "turn_started") running = true;
        groups = new Map();
        seen();
        if (pause && !pause.over) Object.assign(pause, { over: true, resumed: at, rev: String(seq) });
        break;
      case "turn_finished": {
        running = false;
        // One it asked before finishing still wants an answer, which starts the next turn.
        if (event.outcome !== "finished") drop(seq);
        for (const entry of entries) {
          if (entry.is === "steps" && entry.active) {
            entry.active = false;
            entry.rev += "e";
          }
        }
        groups = new Map();
        if (event.outcome === "failed") push({ ...base, is: "failed", error: event.error ?? "" });
        if (event.outcome === "interrupted" && (!pause || pause.over)) push({ ...base, is: "stopped" });
        break;
      }
      case "pr_changed":
        seen();
        pr = push({ ...base, is: "pr", pr: event.pr, note: event.note, seq, open: true });
        break;
      case "archived":
        drop(seq);
        push({ ...base, is: "note", text: `Archived${ARCHIVED[event.why] ?? ""}.` });
        break;
      case "restored":
        push({ ...base, is: "note", text: "Restored from the archive." });
        break;
      case "created":
      case "renamed":
      case "pinned":
        break;
      default:
        // A newer mehd. Saying nothing here would be the silent hole we promise not to have.
        push({ ...base, is: "note", text: "Something happened that this version of meh can't show." });
    }
  }
  return entries.flatMap(withCards);

  function seen() {
    if (!pr?.open) return;
    pr.open = false;
    pr.rev += "e";
  }

  /** Nobody is waiting for an answer anymore. */
  function drop(seq: number) {
    for (const asked of questions.values()) fold(asked, null, seq);
  }

  function fold(asked: Of<"question">, answer: Answer | null, seq: number) {
    if (!questions.delete(asked.id)) return;
    const { key, at, question, choices } = asked;
    entries[entries.indexOf(asked)] = { key, at, rev: String(seq), is: "answered", question, choices, answer };
  }
}

function withCards(entry: Entry): Entry[] {
  if (entry.is !== "steps") return [entry];
  const cards = entry.steps.flatMap((step) =>
    (step.result ?? []).flatMap((block, index): Entry[] => {
      if (!standsAlone(block)) return [];
      const ref = { seq: step.seq, index };
      const key = `${step.id}/${index}`;
      return [{ key, rev: String(step.seq), at: entry.at, is: "card", placed: { block, ref }, by: step }];
    }),
  );
  return [entry, ...cards];
}
