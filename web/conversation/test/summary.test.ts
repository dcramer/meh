import assert from "node:assert/strict";
import { test } from "node:test";
import { type Item, type Turn, isPending, lead, shownResults, stretches } from "../src/items.ts";
import { presentation } from "../src/summary.ts";
import type { Block, ConversationView, Event, EventKind, PullRequest, SubthreadEnd, Widget } from "../src/proto.ts";
import { events, outlined, told } from "./from-rust.ts";
import { failed, finished, hadNothing, interrupted, log, reduced, replied, said, started, step, you } from "./log-of.ts";

const note = (text: string): EventKind => ({ kind: "note", text });
const memoryChanged: EventKind = { kind: "memory_changed", content_hash: "abc123" };
const yourTurn: EventKind = { kind: "note", text: "It waits for you.", waits_for_you: true };
const asked: EventKind = { kind: "asked", id: "q", question: "Which?", choices: ["A", "B"], pick: 0 };
const secretAsked: EventKind = { kind: "secret_asked", id: "s", name: "API_KEY", why: "Deploy", minutes: 10 };
const permissionNote: EventKind = { kind: "note", text: "Add Postgres?", permission: { id: "perm1" } };
const plan = (...status: ("pending" | "doing" | "done")[]): EventKind => ({ kind: "plan", items: status.map((one, i) => ({ text: `Item ${i + 1}`, status: one })) });
const image: Block = { type: "image", mime: "image/png", data: { base64: "" } };
const file: Block = { type: "resource", uri: "file:///a.csv", mime: "text/csv", data: { base64: "" } };
const pr: PullRequest = { number: 1, url: "https://x.test/1", state: "open", checks: "failing", changes_requested: false, status: "checks_fail" };
const subDone = (thread: string, summary = "Done.", end: SubthreadEnd = "finished", extra: Partial<Extract<EventKind, { kind: "subthread_finished" }>> = {}): EventKind =>
  ({ kind: "subthread_finished", thread, title: `Sub ${thread}`, summary, end, ...extra });

const turnsOf = (...kinds: EventKind[]) => reduced(log(...kinds), true);

const shown = (turn: Turn, view: ConversationView = "summary"): Item[] => {
  const { lead: leadItems, stretches: all } = presentation(turn, view);
  return [...leadItems, ...all.flatMap(({ items, work }) => items.filter((item) => !work.has(item) && !isPending(item)))];
};
const work = (turn: Turn, view: ConversationView = "summary"): Item[] =>
  presentation(turn, view).stretches.flatMap((stretch) => [...stretch.work]);
const keys = (items: Item[]) => items.map(({ key }) => key);
const kinds = (items: Item[]) => items.map(({ is }) => is);

test("transcript mode stretches() and lead() are byte-for-byte unchanged across all from-rust fixtures", () => {
  for (const fixture of [events, outlined, told]) {
    const turns = reduced(fixture);
    for (const turn of turns.all) {
      const direct = { lead: lead(turn), stretches: stretches(turn) };
      const viaPresentation = presentation(turn, "transcript");
      assert.deepEqual(viaPresentation, direct);
    }
  }
});

test("same turn renders identical visible items whether whole or outlined (Skipped) in summary mode", () => {
  const visible = (ev: Event[]) =>
    reduced(ev).all.map((turn) => ({
      key: turn.key,
      shown: keys(shown(turn, "summary")),
      hasWork: presentation(turn, "summary").stretches.map(({ work: w }) => w.size > 0),
    }));
  assert.ok(outlined.some((event) => event.kind === "skipped"));
  assert.deepEqual(visible(outlined), visible(told));

  const longAnalysis = "Here is the detailed root cause analysis explaining how the token refresh race happened across concurrent requests and why serializing the refresh loop fixes it cleanly without adding latency.";
  const wholeEvents = log(
    you("u1", "Investigate and fix"),
    started,
    said("m1", "Looking at the code."),
    step("s1", "read", "auth.rs"),
    said("m2", longAnalysis),
    step("s2", "edit", "MEMORY.md"),
    memoryChanged,
    said("m3", "Done!"),
    finished,
  );
  const outlinedEvents: Event[] = [
    wholeEvents[0]!,
    wholeEvents[1]!,
    wholeEvents[2]!,
    { seq: wholeEvents[3]!.seq, at_ms: wholeEvents[3]!.at_ms, kind: "skipped", last: wholeEvents[3]!.seq, steps: 1, failed: 0 },
    wholeEvents[4]!,
    { seq: wholeEvents[5]!.seq, at_ms: wholeEvents[5]!.at_ms, kind: "skipped", last: wholeEvents[5]!.seq, steps: 1, failed: 0 },
    wholeEvents[6]!,
    wholeEvents[7]!,
    wholeEvents[8]!,
  ];
  assert.deepEqual(visible(outlinedEvents), visible(wholeEvents));
  assert.deepEqual(visible(wholeEvents)[0]!.shown, ["u1", "m2", "m3"]);
});

test("text-only answer protection keeps last said despite trailing steps and protects long prose before a short closing", () => {
  const longText = "This is a substantive synthesis paragraph that is comfortably longer than one hundred and sixty characters so isShort() returns false and it stays visible above a brief confirmation.";

  const trailingSteps = turnsOf(
    you("u1"),
    started,
    said("m1", "Checking files."),
    step("s1", "read", "a.rs"),
    said("m2", "Fixed the race condition."),
    step("s2", "edit", "MEMORY.md"),
    memoryChanged,
    finished,
  ).last!;
  assert.deepEqual(keys(shown(trailingSteps, "summary")), ["u1", "m2"]);
  assert.ok(work(trailingSteps, "summary").some(({ key }) => key === "m1"));

  const shortClosing = turnsOf(
    you("u2"),
    started,
    said("m1", "Starting."),
    step("s1", "read", "a.rs"),
    said("m2", longText),
    step("s2", "edit", "MEMORY.md"),
    said("m3", "Updated memory."),
    finished,
  ).last!;
  assert.deepEqual(keys(shown(shortClosing, "summary")), ["u2", "m2", "m3"]);
  assert.equal(presentation(shortClosing, "summary").stretches[0]!.answer?.key, "m2");
  assert.ok(work(shortClosing, "summary").some(({ key }) => key === "m1"));

  const twoShort = turnsOf(
    you("u3"),
    started,
    said("m1", "Looking."),
    step("s1", "read", "a.rs"),
    said("m2", "Fixed it."),
    finished,
  ).last!;
  assert.deepEqual(keys(shown(twoShort, "summary")), ["u3", "m2"]);

  const twoLong = turnsOf(
    you("u4"),
    started,
    said("m1", `${longText} First.`),
    step("s1", "read", "a.rs"),
    said("m2", `${longText} Second.`),
    finished,
  ).last!;
  assert.deepEqual(keys(shown(twoLong, "summary")), ["u4", "m2"]);
});

test("Summary leaves a quiet turn's last words out only in a Space", () => {
  const events = log(you("u1"), started, step("s1", "run", "check"), said("m1", "Nothing to report."), hadNothing);
  const shownIn = (inSpace: boolean) => keys(shown(reduced(events, inSpace).last!, "summary"));
  assert.deepEqual(shownIn(false), ["u1", "m1"]);
  assert.deepEqual(shownIn(true), ["u1"]);
});

test("memory_changed folds in summary mode both mid-turn and in post-turn orphan turns without hiding user_notify notes", () => {
  const turn = turnsOf(
    you("u1"),
    started,
    step("s1", "edit", "MEMORY.md"),
    memoryChanged,
    note("Build finished on atlas."),
    said("m1", "All set."),
    finished,
  ).last!;
  assert.deepEqual(kinds(shown(turn, "transcript")), ["message", "note", "note", "said"]);
  assert.deepEqual(kinds(shown(turn, "summary")), ["message", "note", "said"]);
  assert.ok(shown(turn, "summary").some((item) => item.is === "note" && item.text === "Build finished on atlas."));
  assert.ok(work(turn, "summary").some((item) => item.is === "note" && item.isMemory));

  const orphanTurns = turnsOf(
    you("u1", "Update memory"),
    started,
    step("s1", "edit", "MEMORY.md"),
    said("m1", "Saved."),
    finished,
    memoryChanged,
    you("u2", "Thanks"),
    started,
    said("m2", "Welcome."),
    finished,
    memoryChanged,
  );
  assert.equal(orphanTurns.all.length, 4);
  const middleOrphan = orphanTurns.all[1]!;
  const trailingOrphan = orphanTurns.all[3]!;
  assert.equal(middleOrphan.begun, false);
  assert.equal(trailingOrphan.begun, false);
  assert.deepEqual(kinds(shown(middleOrphan, "transcript")), ["note"]);
  assert.deepEqual(kinds(shown(middleOrphan, "summary")), []);
  assert.deepEqual(kinds(shown(trailingOrphan, "transcript")), ["note"]);
  assert.deepEqual(kinds(shown(trailingOrphan, "summary")), []);
});

test("incoming subthread messages, contacts, and waits fold in summary mode while human and artifact messages stay visible", () => {
  const fromThread: EventKind = {
    kind: "user_message",
    id: "sub-msg",
    content: [{ type: "text", text: 'From the thread "Fix auth", not the person:\n\nTests pass.' }],
    device: null,
    from: { thread: "t-sub", title: "Fix auth" },
    queued: false,
  };
  const fromArtifact: EventKind = {
    kind: "user_message",
    id: "art-msg",
    content: [{ type: "text", text: "Exported CSV" }],
    device: null,
    artifact: { artifact: "art-1", name: "Budget" },
    queued: false,
  };
  const adopted: EventKind = { kind: "subthread_adopted", thread: "t-old", title: "Old thread" };
  const splitOff: EventKind = { kind: "thread_split_off", thread: "t-new", title: "New thread", subthread: true };
  const waited: EventKind = { kind: "wait_over", id: "w1", end: "happened", note: "Subthread finished." };

  const wakeTurn = turnsOf(
    fromThread,
    started,
    adopted,
    splitOff,
    step("s1", "read", "MEMORY.md"),
    said("m1", "Both checks passed."),
    finished,
  ).last!;
  assert.deepEqual(kinds(shown(wakeTurn, "transcript")), ["message", "contact", "contact", "said"]);
  assert.deepEqual(kinds(shown(wakeTurn, "summary")), ["said"]);
  const foldedKinds = new Set(kinds(work(wakeTurn, "summary")));
  for (const expected of ["message", "contact", "steps"] as const) {
    assert.ok(foldedKinds.has(expected), `expected ${expected} to fold into stretch.work`);
  }

  const waitedTurn = turnsOf(waited, started, step("s2", "run", "check"), said("m3", "Timer done."), finished).last!;
  assert.deepEqual(kinds(shown(waitedTurn, "transcript")), ["waited", "said"]);
  assert.deepEqual(kinds(shown(waitedTurn, "summary")), ["said"]);
  assert.ok(work(waitedTurn, "summary").some((item) => item.is === "waited"));

  const artifactTurn = turnsOf(fromArtifact, started, said("m2", "Got it."), finished).last!;
  assert.deepEqual(kinds(shown(artifactTurn, "summary")), ["message", "said"]);

  const threadAnsweredTurn = turnsOf(
    you("u-ask", "Start"),
    started,
    asked,
    { kind: "answered", id: "q", answer: "A", device: "d1", from: { thread: "t-helper", title: "Helper" }, queued: false },
    said("m-ans", "Proceeding with A."),
    finished,
  ).last!;
  assert.ok(shown(threadAnsweredTurn, "summary").some((item) => item.is === "message" && item.answers?.question === "Which?"));
});

test("always-visible items stay outside the fold in summary mode", () => {
  const turn = turnsOf(
    you("u1"),
    started,
    replied("r1", "Explicit reply."),
    { kind: "shown", content: [image], by: "show" },
    { kind: "shown", content: [file], by: "show" },
    { kind: "suggested", id: "sug1", title: "Follow up", why: "Tests", prompt: "Run tests" },
    permissionNote,
    yourTurn,
    { kind: "pr_changed", pr, note: "Checks failed on #1." },
    asked,
    secretAsked,
    said("m1", "Final."),
    interrupted,
  ).last!;
  const visibleKinds = new Set(kinds(shown(turn, "summary")));
  for (const expected of ["message", "reply", "gallery", "card", "suggestions", "permission", "yourTurn", "pr", "question", "secret", "said", "stopped"] as const) {
    assert.ok(visibleKinds.has(expected), `expected ${expected} to stay visible in summary mode`);
  }

  const pausedTurn = turnsOf(
    you("u2"),
    started,
    step("s1", "run", "build"),
    { kind: "paused", window: "5-hour", until_ms: 999999, auto_resume: false, tries_again: false },
  ).last!;
  assert.ok(kinds(shown(pausedTurn, "summary")).includes("pause"), "active pause stays visible");
});

test("subthreads: failed and shown stay visible while unpinned fold into stretch.work", () => {
  const waking = turnsOf(
    subDone("s1", "Finished cleanly."),
    started,
    step("st1", "read", "report.md"),
    said("m1", "Synthesized."),
    finished,
  ).last!;
  assert.deepEqual(kinds(shown(waking, "transcript")), ["subthreads", "said"]);
  assert.deepEqual(kinds(shown(waking, "summary")), ["said"]);
  assert.ok(work(waking, "summary").some((item) => item.is === "subthreads"));

  const failedSub = turnsOf(
    subDone("s2", "Timed out.", "failed"),
    started,
    step("st1", "read", "log.txt"),
    said("m2", "Investigating."),
    finished,
  ).last!;
  assert.deepEqual(kinds(shown(failedSub, "summary")), ["subthreads", "said"]);

  const shownSub = turnsOf(
    subDone("s3", "Delivered artifact.", "finished", { shown: { at: "1.0", title: "Report", kind: "text" } }),
    started,
    said("m3", "Ready."),
    finished,
  ).last!;
  assert.deepEqual(kinds(shown(shownSub, "summary")), ["subthreads", "said"]);

  const inBody = turnsOf(
    you("u1"),
    started,
    subDone("a", "Done."),
    subDone("b", "Crashed.", "failed"),
    said("m4", "Summary."),
    finished,
  ).last!;
  const shownSubs = shown(inBody, "summary").filter((item) => item.is === "subthreads").flatMap(shownResults);
  const foldedSubs = work(inBody, "summary").filter((item) => item.is === "subthreads").flatMap(shownResults);
  assert.deepEqual(shownSubs.map((r) => r.thread), ["b"]);
  assert.deepEqual(foldedSubs.map((r) => r.thread), ["a"]);

  const mixedPreTurn = turnsOf(
    subDone("pre-ok", "Finished cleanly."),
    subDone("pre-fail", "Crashed.", "failed"),
    started,
    said("m5", "Handled."),
    finished,
  ).last!;
  const preShown = shown(mixedPreTurn, "summary").filter((item) => item.is === "subthreads").flatMap(shownResults);
  const preFolded = work(mixedPreTurn, "summary").filter((item) => item.is === "subthreads").flatMap(shownResults);
  assert.deepEqual(preShown.map((r) => r.thread), ["pre-fail"]);
  assert.deepEqual(preFolded.map((r) => r.thread), ["pre-ok"]);
});

test("plans stay inside stretch.work in summary mode without nulling turn.plan", () => {
  const running = turnsOf(
    you("u1"),
    started,
    plan("done", "doing", "pending"),
    step("s1", "run", "cargo test", { status: "running" }),
  ).last!;
  const transcript = presentation(running, "transcript");
  assert.ok(transcript.stretches.at(-1)!.plan, "transcript promotes active plan");

  const summary = presentation(running, "summary");
  assert.equal(summary.stretches.at(-1)!.plan, null, "summary skips bringDownPlan");
  assert.ok(summary.stretches.at(-1)!.work.has(running.plan!), "plan remains in stretch.work");
  assert.ok(running.plan, "turn.plan is not nulled");
});

test("widgets fold into stretch.work in summary mode while staying visible in transcript mode", () => {
  const widget: Widget = { title: "Sentry", blocks: [{ block: "text", text: "3 issues" }] };
  const turns = turnsOf(you("u1"), started);
  const stepEvent: Event = { seq: 3, at_ms: 180_000, ...step("s1", "other", "sentry.search") };
  turns.apply(stepEvent, widget);
  turns.apply({ seq: 4, at_ms: 240_000, ...said("m1", "Found 3 issues.") });
  turns.apply({ seq: 5, at_ms: 300_000, ...finished });
  const turn = turns.last!;
  assert.ok(shown(turn, "transcript").some((item) => item.is === "widgets"));
  assert.ok(!shown(turn, "summary").some((item) => item.is === "widgets"));
  assert.ok(work(turn, "summary").some((item) => item.is === "widgets"));
  const summaryItems = presentation(turn, "summary").stretches[0]!.items;
  const widgetIdx = summaryItems.findIndex((item) => item.is === "widgets");
  const answerIdx = summaryItems.findIndex((item) => item.key === "m1");
  assert.ok(widgetIdx >= 0 && widgetIdx < answerIdx, "folded widget stays chronologically before the promoted answer");
});

test("an earlier failed turn stays visible after a later succeeding turn in summary mode", () => {
  const turns = turnsOf(
    you("u1", "Deploy"),
    started,
    step("s1", "run", "deploy"),
    failed,
    you("u2", "Try again"),
    started,
    step("s2", "run", "deploy"),
    said("m2", "Deployed cleanly."),
    finished,
  );
  assert.equal(turns.all.length, 2);
  assert.ok(shown(turns.all[0]!, "summary").some((item) => item.is === "failed"));
  assert.deepEqual(keys(shown(turns.all[1]!, "summary")), ["u2", "m2"]);
});

test("pre-turn from-thread messages stay hidden by default in summary mode but remain revealable via stretch.work", () => {
  const preTurnMsg: EventKind = {
    kind: "user_message",
    id: "sub-orphan",
    content: [{ type: "text", text: 'From the thread "Helper", not the person:\n\nUnique searchable finding.' }],
    device: null,
    from: { thread: "t-helper", title: "Helper" },
    queued: false,
  };
  const turns = turnsOf(
    you("u1", "Start"),
    started,
    said("m1", "Working on it."),
    finished,
    preTurnMsg,
  );
  assert.equal(turns.all.length, 2);
  const orphan = turns.all[1]!;
  assert.equal(orphan.begun, false);
  assert.deepEqual(shown(orphan, "summary"), [], "hidden by default in summary mode");
  const folded = work(orphan, "summary");
  assert.equal(folded.length, 1);
  assert.equal(folded[0]!.key, "sub-orphan", "available in stretch.work so search reveal can open it");
  assert.equal(presentation(orphan, "transcript").stretches.length, 0, "transcript mode stays unchanged");
});

test("outside a Space, summary mode keeps what other threads say and what arrives between turns", () => {
  const fromThread: EventKind = { kind: "user_message", id: "more", content: [{ type: "text", text: "The CSV too." }], device: null, from: { thread: "t-lead", title: "Lead" }, queued: false };
  const asks = [you("u"), started, said("m1", "On it."), finished, fromThread, started, step("s", "run", "npm test"), said("m2", "Both work."), finished];
  assert.deepEqual(kinds(shown(reduced(log(...asks)).last!)), ["message", "said"]);
  assert.deepEqual(kinds(shown(reduced(log(...asks), true).last!)), ["said"]);

  const between = [you("u"), started, said("m1", "Started it."), finished, subDone("t1")];
  assert.deepEqual(kinds(shown(reduced(log(...between)).last!)), ["subthreads"]);
  assert.deepEqual(kinds(shown(reduced(log(...between), true).last!)), []);
});
