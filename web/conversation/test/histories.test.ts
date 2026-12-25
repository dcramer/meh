import assert from "node:assert/strict";
import { test } from "node:test";
import { type Item, type Turn, isRunning, isUnseen, lead, picturesIn, runningNow, stretches, withItsOwn } from "../src/items.ts";
import type { BackgroundTask, Block, Event, EventKind } from "../src/proto.ts";
import { Turns } from "../src/turns.ts";
import { made, status, stepLine, worked } from "../src/words.ts";
import { MINUTE, failed, finished, interrupted, queued, delivered, replied, said, started, you } from "./log-of.ts";

const HISTORIES = 1000;
const EVENTS = 60;
const MAY_LEAVE_A_FINISHED_TURN: ReadonlySet<Item["is"]> = new Set(["yourTurn", "suggestions"]);

type Its = Extract<EventKind, { kind: "step" }>;

function randomly(seed: number) {
  let state = seed;
  const next = () => {
    state = (state + 0x6d2b79f5) | 0;
    let mixed = Math.imul(state ^ (state >>> 15), 1 | state);
    mixed = (mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)) ^ mixed;
    return ((mixed ^ (mixed >>> 14)) >>> 0) / 2 ** 32;
  };
  const below = (most: number) => Math.floor(next() * most);
  return { below, one: <T>(all: readonly T[]): T | undefined => all[below(all.length)] };
}

const picture: Block = { type: "image", mime: "image/png", data: { base64: "" } };
const page: Block = { type: "resource", uri: "ui://a.html", mime: "text/html", data: { text: "" } };

function history(seed: number): Event[] {
  const { below, one } = randomly(seed);
  const open = new Map<string, Its>();
  const waiting: string[] = [];
  const waits: string[] = [];
  const asked: string[] = [];
  const secrets: string[] = [];
  const suggested: string[] = [];
  const starters: string[] = [];
  let behind: BackgroundTask[] = [];
  let made = 0;
  const id = (what: string) => `${what}${++made}`;
  const tasks = (): EventKind => ({ kind: "background", tasks: behind });
  const helpers = () => ["a", "b", ...starters];
  const take = (from: string[]) => from.splice(below(from.length), 1)[0];

  const begins = (helper?: string): EventKind => {
    const its: Its = { kind: "step", id: id("step"), action: "edit", subject: "a.ts", status: "running", ...(helper && { helper }), ...(!below(3) && { files: [{ path: `${below(3)}.ts`, added: 1 + below(9), removed: 0 }] }) };
    open.set(its.id, its);
    if (starters.length < 2) starters.push(its.id);
    return its;
  };
  const ends = (): EventKind | undefined => {
    const its = one([...open.values()]);
    if (!its) return;
    open.delete(its.id);
    const result = one<Block[]>([[], [picture], [picture], [page]]);
    if (!below(4)) {
      open.set(its.id, its);
      return { ...its, ...(result?.length && { result }) };
    }
    return { ...its, status: below(5) ? "done" : "failed", files: [{ path: `${below(3)}.ts`, added: 1 + below(9), removed: 1 }], ...(result?.length && { result }) };
  };

  const kinds: (() => EventKind | undefined)[] = [
    () => started, () => started, () => started,
    () => finished, () => finished, () => failed, () => interrupted,
    () => begins(), () => begins(),
    () => begins(one(behind)?.helper), () => begins(one(helpers())),
    ends, ends, ends, ends,
    () => ({ kind: "step", id: id("step"), action: "read", subject: "a.ts", status: "done" }),
    () => {
      behind = helpers().filter(() => below(2)).map((helper) => ({ id: `task ${helper}`, subject: helper, helper }));
      return tasks();
    },
    () => you(id("message")),
    () => {
      waiting.push(id("message"));
      return queued(waiting.at(-1) ?? "");
    },
    () => (waiting.length ? delivered(...waiting.splice(0)) : undefined),
    () => said(id("said")),
    () => replied(id("reply")),
    () => ({ kind: "shown", content: [one([picture, page]) ?? page], by: "toy" }),
    () => ({ kind: "screen_used", by: "toy", id: String(below(2)), title: "Screen", content: [picture] }),
    () => ({ kind: "plan", items: [{ text: "One", status: "doing" }] }),
    () => ({ kind: "compacted" }),
    () => ({ kind: "note", text: "Note." }),
    () => ({ kind: "note", text: "Yours.", waits_for_you: true }),
    () => ({ kind: "paused", window: "5-hour", until_ms: 0, auto_resume: true, tries_again: !below(2) }),
    () => ({ kind: "resumed" }),
    () => {
      asked.push(id("question"));
      return { kind: "asked", id: asked.at(-1) ?? "", question: "Which?", choices: ["A", "B"], pick: 0 };
    },
    () => {
      const question = take(asked);
      if (question === undefined) return;
      return one<EventKind>([{ kind: "answered", id: question, answer: "A", device: "phone" }, { kind: "question_withdrawn", id: question, question: "Which?", dismissed: true }]);
    },
    () => {
      secrets.push(id("secret"));
      return { kind: "secret_asked", id: secrets.at(-1) ?? "", name: one(["A_KEY", "B_KEY"]) ?? "", why: "To try it.", minutes: 60 };
    },
    () => {
      const secret = take(secrets);
      if (secret === undefined) return;
      const its = { id: secret, name: "A_KEY", device: "phone" };
      return one<EventKind>([{ kind: "secret_given", ...its, path: "/secrets/A_KEY", until_ms: EVENTS * MINUTE }, { kind: "secret_declined", ...its }, { kind: "secret_withdrawn", id: secret, name: "A_KEY" }]);
    },
    () => {
      suggested.push(id("suggestion"));
      return { kind: "suggested", id: suggested.at(-1) ?? "", title: "Next", why: "", prompt: "" };
    },
    () => {
      const suggestion = take(suggested);
      return suggestion === undefined ? undefined : { kind: "suggestion_over", id: suggestion, end: "here" };
    },
    () => {
      waits.push(id("wait"));
      return { kind: "waiting", id: waits.at(-1) ?? "", for: { what: "threads", threads: ["s", "t"] }, text: "s and t", until_ms: 0 };
    },
    () => {
      const wait = take(waits);
      return wait === undefined ? undefined : { kind: "wait_over", id: wait, end: "happened", note: "They finished." };
    },
    () => ({ kind: "goal_edited", id: "g", text: "All tests pass" }),
    () => ({ kind: "goal_over", id: "g", end: "met", note: "All 12 pass." }),
    () => ({ kind: "subthread_finished", thread: one(["s", "t"]) ?? "s", title: "Sub", summary: "Done.", end: "finished" }),
    () => ({ kind: "pr_changed", pr: { number: 1 + below(2), url: "https://x.test/1", state: "open", checks: "failing", changes_requested: false, status: "checks_fail" }, note: one(["", "Checks failed."]) ?? "" }),
    () => {
      if (below(4)) return;
      behind = [];
      return { kind: "archived", why: "merged" };
    },
  ];

  const events: Event[] = [];
  while (events.length < EVENTS) {
    const kind = one(kinds)?.();
    if (kind) events.push({ seq: events.length + 1, at_ms: events.length * MINUTE, ...kind });
  }
  return events;
}

function look({ rev, ...item }: Item): string {
  if (item.is === "card") return JSON.stringify({ ...item, by: null });
  if (item.is === "gallery") return JSON.stringify({ ...item, pictures: item.pictures.map((one) => ({ ...one, by: null })) });
  return JSON.stringify(item.is === "question" ? { ...item, page: item.page?.block } : item);
}

function drawn(turn: Turn) {
  const { key, state, files, workedMs, workingSince, leadCount, quiet, pr } = turn;
  const items = new Map(turn.items.map((item) => [item, { rev: item.rev, look: look(item) }]));
  const about = JSON.stringify([key, state, [...files], workedMs, workingSince, leadCount, quiet, pr]);
  return { items, look: [about, ...[...items.values()].map((item) => item.look)].join("\n"), isDone: state === "done" };
}

const looks = (turns: Turns) => turns.all.map((turn) => drawn(turn).look);

const stepsOf = (turn: Turn) => turn.items.flatMap((item) => (item.is === "steps" ? withItsOwn(item.steps) : []));

function draws(turns: Turns, background: readonly BackgroundTask[]) {
  for (const { helper } of background) if (helper !== undefined) turns.latestOf(helper);
  for (const turn of turns.all) {
    const now = runningNow(turn);
    status(turn, { trouble: "", isAway: false, cutOff: null }, now?.steps[0]);
    stepsOf(turn).forEach(stepLine);
    for (const stretch of stretches(turn)) {
      worked(stretch, turn, 0);
      picturesIn(stretch);
    }
    lead(turn);
    made(turn);
    isUnseen(turn);
  }
}

test("whatever comes after whatever, each thing stays with its turn, and the page knows which turns changed", () => {
  for (let seed = 1; seed <= HISTORIES; seed++) {
    const turns = new Turns();
    const told = new Map<string, Its>();
    const events: Event[] = [];
    let before = new Map<Turn, ReturnType<typeof drawn>>();
    let background: BackgroundTask[] = [];
    for (const event of history(seed)) {
      const beganAgain = event.kind === "step" && event.status === "running" && turns.all.flatMap(stepsOf).some(({ id, cutOff }) => id === event.id && cutOff);
      if (beganAgain) continue;
      events.push(event);
      const at = `history ${seed}, ${event.kind} at ${event.seq}`;
      turns.changes();
      turns.apply(event);
      if (event.kind === "step") told.set(event.id, event);
      if (event.kind === "background") background = event.tasks;
      if (event.kind === "archived") background = [];
      const changed = turns.changes();
      const behind = new Set(background.map(({ helper }) => helper));
      assert.doesNotThrow(() => draws(turns, background), at);

      const now = new Map(turns.all.map((turn) => [turn, drawn(turn)]));
      const seen = new Set<string>();
      for (const [turn, { items, look }] of now) {
        const was = before.get(turn);
        assert.ok(changed.has(turn) || look === was?.look, `${at}: ${turn.key} changed, and the page isn't told`);
        for (const [item, is] of was?.items ?? []) {
          const itIs = items.get(item);
          if (itIs) assert.ok(itIs.rev > is.rev || itIs.look === is.look, `${at}: ${item.is} ${item.key} changed, and isn't drawn again`);
          else assert.ok(!was?.isDone || MAY_LEAVE_A_FINISHED_TURN.has(item.is), `${at}: ${item.is} ${item.key} left ${turn.key}, which was over`);
        }
        const files = new Map([...turn.files.keys()].map((path) => [path, { added: 0, removed: 0 }]));
        for (const step of stepsOf(turn)) {
          assert.ok(!seen.has(step.id), `${at}: ${step.id} is there twice`);
          seen.add(step.id);
          assert.equal(step.status, told.get(step.id)?.status, `${at}: ${step.id}`);
          if (behind.has(step.helper)) assert.ok(!step.cutOff, `${at}: ${step.id} is shown as cut off, and its agent still runs`);
          if (event.kind === "step" && step.id === event.id && turn.state !== "paused" && turn.state !== "done") assert.ok(!step.cutOff, `${at}: ${step.id} is shown as cut off, and just came`);
          if ((turn.state === "paused" || turn.state === "done") && isRunning(step)) assert.ok(behind.has(step.helper), `${at}: ${step.id} still runs in ${turn.key}, which is ${turn.state}`);
          for (const { path, added, removed } of step.files ?? []) {
            const all = files.get(path);
            assert.ok(all, `${at}: ${path} isn't in ${turn.key}`);
            all.added += added;
            all.removed += removed;
          }
        }
        assert.deepEqual(turn.files, files, `${at}: files in ${turn.key}`);
      }
      assert.equal(seen.size, told.size, `${at}: a step is missing`);
      for (const helper of behind) {
        const latest = turns.latestOf(helper ?? "").map(({ id }) => id);
        assert.deepEqual(latest, [...told.values()].filter((step) => step.helper === helper).map(({ id }) => id).slice(-4), `${at}: the latest of ${helper}`);
      }
      before = now;
    }
    const again = new Turns();
    again.showBehind(background);
    for (const event of events) again.apply(event);
    assert.deepEqual(looks(again), looks(turns), `history ${seed}, from the start`);
  }
});
