import assert from "node:assert/strict";
import { test } from "node:test";
import { type Item, type Turn, isPending, textsOf } from "../src/items.ts";
import type { Block, ConversationView, Event, EventKind } from "../src/proto.ts";
import { presentation } from "../src/summary.ts";
import { delivered, failed, finished, hadNothing, interrupted, log, queued, reduced, replied, said, started, step, you } from "./log-of.ts";

const nameOf = (item: Item): string => ("content" in item ? textsOf(item.content).join(" / ").replace(/\s+/g, " ") : item.is);

function drawn(turn: Turn, view: ConversationView): string[] {
  return presentation(turn, view).stretches.flatMap(({ items, work }) => {
    const folded = items.filter((item) => work.has(item)).map(nameOf);
    return [...(folded.length ? [`▸ ${folded.join(" | ")}`] : []), ...items.filter((item) => !work.has(item) && !isPending(item)).map(nameOf)];
  });
}

let id = 0;
const says = (what: string): EventKind => said(`m${++id}`, what);
const works = (): EventKind => step(`s${++id}`, "run", "npm test");
const writes = (what: string): EventKind[] => {
  const message = `u${++id}`;
  return [queued(message, what), delivered(message)];
};
const question: EventKind = { kind: "asked", id: "q", question: "Which one?", choices: ["A", "B"], pick: 0 };
const answered: EventKind = { kind: "answered", id: "q", answer: "A", device: "laptop", queued: false };
const subthreadDone: EventKind = { kind: "subthread_finished", thread: "t", title: "Fix the export", summary: "Fixed.", end: "finished" };
const showing: Block = { type: "image", mime: "image/png", data: { base64: "" } };

const LONG = "The export stops because the worker drops its lock before the last page is written. ".repeat(5).trim();
const MEDIUM = "The export stops because the worker drops its lock before the last page is written, so the second worker starts over and both of them write the same page into the file.";

type Case = { events: EventKind[]; summary: string[] };

const TURNS_ONCE_DRAWN_WRONG: Record<string, Case> = {
  "short notes fold into the row above the answer": {
    events: [says("I'll look."), works(), says("Found it."), works(), says("Fixed.")],
    summary: ["▸ I'll look. | steps | Found it. | steps", "Fixed."],
  },
  "a single message has nothing to fold": {
    events: [says("Hi.")],
    summary: ["Hi."],
  },
  "the answer before a short sign-off stays": {
    events: [says("I'll look."), works(), says(MEDIUM), works(), says("Tests pass.")],
    summary: ["▸ I'll look. | steps | steps", MEDIUM, "Tests pass."],
  },
  "work after the last words changes nothing": {
    events: [says("I'll look."), works(), says("Fixed."), works()],
    summary: ["▸ I'll look. | steps | steps", "Fixed."],
  },
  "a long message stays, wherever it is": {
    events: [says(LONG), works(), says("On it."), works(), says("Fixed.")],
    summary: ["▸ steps | On it. | steps", LONG, "Fixed."],
  },
  "a list stays": {
    events: [says("Two causes:\n\n- the lock\n- the cache"), works(), says("Fixed.")],
    summary: ["▸ steps", "Two causes: - the lock - the cache", "Fixed."],
  },
  "code stays": {
    events: [says("Run this:\n\n```sh\nnpm start\n```"), works(), says("Fixed.")],
    summary: ["▸ steps", "Run this: ```sh npm start ```", "Fixed."],
  },
  "a table stays": {
    events: [says("| Test | Time |\n| --- | --- |\n| export | 2s |"), works(), says("Fixed.")],
    summary: ["▸ steps", "| Test | Time | | --- | --- | | export | 2s |", "Fixed."],
  },
  "a link stays": {
    events: [says("It's at https://example.com/1."), works(), says("Fixed.")],
    summary: ["▸ steps", "It's at https://example.com/1.", "Fixed."],
  },
  "a link to a file stays": {
    events: [says("Wrote **[the report](docs/report.md)**."), works(), says("Fixed.")],
    summary: ["▸ steps", "Wrote **[the report](docs/report.md)**.", "Fixed."],
  },
  "the reply to a second message sent before the first answer stays": {
    events: [...writes("The CSV too."), says("Sure, both."), works(), says("Fixed.")],
    summary: ["▸ steps", "Sure, both.", "Fixed."],
  },
  "a question stays": {
    events: [says("Should old exports go too? I'll keep them for now."), works(), says("Fixed.")],
    summary: ["▸ steps", "Should old exports go too? I'll keep them for now.", "Fixed."],
  },
  "a question mark in code isn't a question": {
    events: [says("Looking at `items?.length` first."), works(), says("Fixed.")],
    summary: ["▸ Looking at `items?.length` first. | steps", "Fixed."],
  },
  "a message with a picture stays": {
    events: [{ kind: "agent_message", id: "picture", content: [{ type: "text", text: "Like this." }, showing] }, works(), says("Fixed.")],
    summary: ["▸ steps", "Like this.", "Fixed."],
  },
  "everything after you write stays, and its row stays below the reply": {
    events: [says("I'll look."), works(), says("Found it."), works(), ...writes("Is it the lock?"), says("Yes."), works(), says("Writing the test."), works(), says("Fixed.")],
    summary: ["▸ I'll look. | steps | steps", "Found it.", "Is it the lock?", "▸ steps | steps", "Yes.", "Writing the test.", "Fixed."],
  },
  "a reply that comes late stays": {
    events: [works(), ...writes("Is it the lock?"), says("Tests first."), works(), says("Yes, the lock."), works(), says("Fixed.")],
    summary: ["▸ steps", "Is it the lock?", "▸ steps | steps", "Tests first.", "Yes, the lock.", "Fixed."],
  },
  "everything after you answer a question stays": {
    events: [says("I'll look."), works(), says("There are two."), question, answered, says("Taking A."), works(), says("Fixed.")],
    summary: ["▸ I'll look. | steps", "There are two.", "question", "A", "▸ steps", "Taking A.", "Fixed."],
  },
  "a reply sent on purpose stays": {
    events: [says("I'll look."), works(), replied("r", "It's the lock."), says("Writing the test."), works(), says("Fixed.")],
    summary: ["▸ I'll look. | steps | Writing the test. | steps", "It's the lock.", "Fixed."],
  },
  "a stopped turn keeps its last words": {
    events: [says("I'll look."), works(), says("Found it."), works(), interrupted],
    summary: ["▸ I'll look. | steps | steps", "Found it.", "stopped"],
  },
  "a failed turn keeps its last words": {
    events: [says("I'll look."), works(), says("Found it."), works(), failed],
    summary: ["▸ I'll look. | steps | steps", "Found it.", "failed"],
  },
  "notes fold around a subthread that finished": {
    events: [says("Waiting for it."), subthreadDone, says("It's done."), works(), says("Merged.")],
    summary: ["▸ Waiting for it. | subthreads | It's done. | steps", "Merged."],
  },
  "a quiet turn keeps its last words": {
    events: [says("I'll look."), works(), says("The full run stopped early:\n\n- two code rules"), works(), says("I've fixed both, and it's going again."), hadNothing],
    summary: ["▸ I'll look. | steps | steps", "The full run stopped early: - two code rules", "I've fixed both, and it's going again."],
  },
  "a quiet turn from when agents wrote a marker folds whole": {
    events: [says("I'll look."), works(), says("Nothing for you."), hadNothing],
    summary: ["▸ I'll look. | steps | Nothing for you."],
  },
};

const turnOf = (events: EventKind[]) => reduced(log(you("start"), started, ...events, ...(events.at(-1)!.kind === "turn_finished" ? [] : [finished]))).last!;
const isSpoken = (item: Item) => item.is === "said" || item.is === "reply";

for (const [name, { events, summary }] of Object.entries(TURNS_ONCE_DRAWN_WRONG)) {
  test(name, () => {
    assert.deepEqual(drawn(turnOf(events), "summary"), summary);
  });
}

test("Transcript folds nothing the agent said", () => {
  for (const [name, { events }] of Object.entries(TURNS_ONCE_DRAWN_WRONG)) {
    const turn = turnOf(events);
    if (name.includes("marker")) continue;
    assert.deepEqual(presentation(turn, "transcript").stretches.flatMap(({ work }) => [...work]).filter(isSpoken), [], name);
  }
});

test("Summary folds the notes while the turn still runs, the latest one too", () => {
  const events = [you("start"), started, says("I'll look."), works(), says("Found it."), works()];
  assert.deepEqual(drawn(reduced(log(...events)).last!, "summary"), ["▸ I'll look. | steps | Found it. | steps"]);
  assert.deepEqual(drawn(reduced(log(...events, question)).last!, "summary"), ["▸ I'll look. | steps | steps", "Found it.", "question"]);
  const written = [...events, ...writes("Is it the lock?"), says("Yes."), works()];
  assert.deepEqual(drawn(reduced(log(...written)).last!, "summary"), ["▸ I'll look. | steps | steps", "Found it.", "Is it the lock?", "▸ steps", "Yes."]);
  assert.deepEqual(drawn(reduced(log(you("start"), started, says(LONG), works())).last!, "summary"), ["▸ steps", LONG]);
});

function random(seed: number) {
  return () => {
    seed = (seed + 0x6d2b79f5) | 0;
    let mixed = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    mixed = (mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)) ^ mixed;
    return ((mixed ^ (mixed >>> 14)) >>> 0) / 4294967296;
  };
}

const TEXTS = ["On it.", "Found it.", MEDIUM, LONG, "Which one?", "- a\n- b", "See https://example.com."];

function randomTurn(seed: number): { events: Event[]; isOver: boolean } {
  const next = random(seed);
  const pick = <T>(all: T[]): T => all[Math.floor(next() * all.length)]!;
  const middle = Array.from({ length: 1 + Math.floor(next() * 12) }, (_, i): EventKind[] => {
    const kind = next();
    if (kind < 0.4) return [step(`s${i}`, "run", "npm test", next() < 0.2 ? { status: "failed" } : {})];
    if (kind < 0.8) return [said(`m${i}`, pick(TEXTS))];
    if (kind < 0.88) return [queued(`u${i}`, "And this?"), delivered(`u${i}`)];
    if (kind < 0.92) return [replied(`r${i}`, pick(TEXTS))];
    if (kind < 0.96) return [{ ...subthreadDone, thread: `t${i}` } as EventKind];
    return [{ kind: "shown", content: [showing], by: "show" }];
  }).flat();
  const isOver = next() < 0.85;
  return { events: log(you("start"), started, ...middle, ...(isOver ? [pick([finished, hadNothing, interrupted, failed])] : [])), isOver };
}

const outlinedFrom = (events: Event[]): Event[] =>
  events.map((event): Event => (event.kind === "step" ? { seq: event.seq, at_ms: event.at_ms, kind: "skipped", last: event.seq, steps: 1, failed: event.status === "failed" ? 1 : 0 } : event));

test("whatever a turn holds, no reply or last word folds and nothing goes missing", () => {
  for (let seed = 1; seed <= 3000; seed++) {
    const { events, isOver } = randomTurn(seed);
    const turn = reduced(events).last!;
    const spoken = turn.items.filter(isSpoken);
    const wroteAt = turn.items.findIndex((item, at) => at > 0 && item.is === "message");
    for (const view of ["transcript", "summary"] as const) {
      const all = presentation(turn, view).stretches;
      const why = `seed ${seed}, ${view}: ${JSON.stringify(events.map((event) => ("content" in event ? [event.kind, textsOf((event.content as Block[]).map((block, index) => ({ block, ref: { seq: event.seq, index } })))] : event.kind)))}`;
      const placed = all.flatMap(({ items }) => items).filter(isSpoken);
      const folded = new Set(all.flatMap(({ work }) => [...work]));
      assert.deepEqual(placed, spoken, `each message is there once, in order. ${why}`);
      for (const item of spoken) {
        const mustStay = view === "transcript" || item.is === "reply" || (wroteAt >= 0 && turn.items.indexOf(item) > wroteAt) || (isOver && item === spoken.at(-1)) || (!["On it.", "Found it.", MEDIUM].includes(nameOf(item)));
        if (mustStay) assert.ok(!folded.has(item), `“${nameOf(item)}” folds. ${why}`);
      }
      const spokenIn = (one: Turn) => drawn(one, view).map((line) => line.replaceAll("away", "steps").replace(/steps( \| steps)+/g, "steps"));
      if (isOver) assert.deepEqual(spokenIn(reduced(outlinedFrom(events)).last!), spokenIn(turn), `it looks the same before its steps are loaded. ${why}`);
    }
  }
});
