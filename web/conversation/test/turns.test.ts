import assert from "node:assert/strict";
import { test } from "node:test";
import { type Item, type ItemOf, type PlacedStep, type Turn, isPending, lead, picturesIn, shownResults, stretches } from "../src/items.ts";
import type { Archived, Block, Event, EventKind, GoalEnd, Made, PermissionEnd, PermissionRow, PrStatus, PullRequest, Step, SubthreadEnd, SubthreadNow } from "../src/proto.ts";
import { type Queued, Turns } from "../src/turns.ts";
import { presentation } from "../src/summary.ts";
import { Log } from "../src/log.ts";
import { made, nextInPlan, restOfPlan, widgetTabLabels, worked } from "../src/formatters.ts";
import { events, outlined, told } from "./from-rust.ts";
import { MINUTE, delivered, failed, finished, hadNothing, interrupted, log, queued, reduced, replied, said, started, step, turnsOf, you } from "./log-of.ts";

const note = (text: string): EventKind => ({ kind: "note", text });
const yourTurn: EventKind = { kind: "note", text: "It waits for you.", waits_for_you: true };
const asked: EventKind = { kind: "asked", id: "q", question: "Which?", choices: ["A", "B"], pick: 0 };
const answer: EventKind = { kind: "answered", id: "q", answer: "A", device: "phone" };
const pr = { number: 1, url: "https://x.test/1", state: "open", checks: "failing", changes_requested: false, status: "checks_fail" } as const;
const news = (what: string): EventKind => ({ kind: "pr_changed", pr, note: what });
const plan = (...status: ("pending" | "doing" | "done")[]): EventKind => ({ kind: "plan", items: status.map((one, i) => ({ text: `Item ${i + 1}`, status: one })) });
const image: Block = { type: "image", mime: "image/png", data: { base64: "" } };
const file: Block = { type: "resource", uri: "file:///a.csv", mime: "text/csv", data: { base64: "" } };

const is = (items: Item[]) => items.map((item) => item.is);
const items = (...kinds: EventKind[]) => turnsOf(...kinds).all.flatMap((turn) => turn.items);
const shown = (turn: Turn) => [...lead(turn), ...stretches(turn).flatMap(({ items, work }) => items.filter((item) => !work.has(item) && !isPending(item)))];
const work = (turn: Turn) => stretches(turn).flatMap((stretch) => [...stretch.work]);
const seenIn = (turn: Turn) => stretches(turn).map((stretch) => picturesIn(stretch).map(({ ref }) => ref));
const only = <K extends Item["is"]>(list: Item[], kind: K): ItemOf<K> => {
  const found = list.filter((item): item is ItemOf<K> => item.is === kind);
  assert.equal(found.length, 1);
  return found[0]!;
};

test("the page takes every event as Rust sends it", () => {
  assert.ok(reduced(events).all.length);
});

const looks = (events: Event[]) => reduced(events).all.map((turn) => ({
  key: turn.key,
  shown: shown(turn).map(({ key }) => key),
  said: stretches(turn).map((stretch) => [worked(stretch, turn, 0), stretch.work.size > 0, stretch.answer?.key]),
  made: made(turn),
  pictures: turn.gallery?.pictures.map(({ key }) => key),
  seen: seenIn(turn),
}));

test("folded, a turn looks the same whether its work is here or not", () => {
  assert.ok(outlined.some((event) => event.kind === "skipped"));
  assert.deepEqual(looks(outlined), looks(told));
});

test("once its work is here, it's as if it never was away", () => {
  const log = new Log(outlined);
  const [end] = told.filter((event) => event.kind === "turn_finished");
  assert.ok(log.put(told.filter((event) => event.seq <= end!.seq)));
  const plain = (events: Event[]) => JSON.stringify(reduced(events).all[0]!.items);
  assert.equal(plain(log.events), plain(told));
});

test("text on its way is still there after a turn is read again", () => {
  const before = turnsOf(you("a"), started);
  before.hear({ live: "text", message: "m", append: "Half a" }, 1);
  const again = turnsOf(you("a"), started);
  again.goOnFrom(before);
  again.hear({ live: "text", message: "m", append: " word" }, 2);
  const said = only(again.last!.items, "said");
  assert.deepEqual(said.content[0]!.block, { type: "text", text: "Half a word" });
});

test("a turn is your message, its work and its answer", () => {
  const { all } = turnsOf(you("a"), started, said("m", "Looking."), step("1", "read", "a"), said("n", "Done."), finished, you("b"), started, said("o"), finished);
  assert.equal(all.length, 2);
  assert.deepEqual(is(all[0]!.items), ["message", "said", "steps", "said"]);
  assert.equal(all[0]!.answer?.key, "n");
  assert.deepEqual(shown(all[0]!).map((item) => item.key), ["a", "m", "n"]);
  assert.deepEqual(is(work(all[0]!)), ["steps"]);
});

test("while a turn is going, what it said, made and told you shows in the order it came", () => {
  const made: EventKind = { kind: "shown", content: [image], by: "show" };
  const turn = turnsOf(you("a"), started, said("m"), step("1", "read", "a"), made, replied("r"), said("n")).last!;
  assert.deepEqual(is(shown(turn)), ["message", "said", "gallery", "reply", "said"]);
  assert.deepEqual(is(work(turn)), ["steps"]);
});

const clusters = (turn: Turn) => stretches(turn).map(({ items, work, settled }) => [is([...work]), items.filter((item) => !work.has(item)).map(({ key }) => key), settled]);

test("each thing it says ends the work before it, and what it's writing isn't said yet", () => {
  const going: EventKind[] = [you("a"), started, said("m"), step("1", "read", "a"), said("n"), step("2", "read", "b")];
  const before = [[[], ["m"], true], [["steps"], ["n"], true]];
  assert.deepEqual(clusters(turnsOf(...going).last!), [...before, [["steps"], [], false]]);
  assert.deepEqual(clusters(turnsOf(...going, you("b")).last!), [...before, [["steps"], ["b"], true], [[], [], false]]);
  assert.deepEqual(clusters(turnsOf(...going, said("o"), finished).last!), [...before, [["steps"], ["o"], true]]);
  const writing = turnsOf(...going);
  writing.hear({ live: "text", message: "o", append: "It" }, MINUTE);
  assert.deepEqual(clusters(writing.last!), [...before, [["steps", "said"], [], false]]);
});

test("only what it said last is its answer, and only once the turn is over", () => {
  const answers = (...events: EventKind[]) => stretches(turnsOf(you("a"), started, said("m"), step("1", "read", "a"), ...events).last!).flatMap(({ answer }) => answer?.key ?? []);
  assert.deepEqual(answers(said("n")), []);
  assert.deepEqual(answers(said("n"), finished), ["n"]);
  assert.deepEqual(answers(finished), []);
  assert.deepEqual(answers(replied("r"), finished), ["r"]);
  assert.deepEqual(answers(replied("r"), said("n"), finished), ["n"]);
});

test("what comes after the answer goes with the work before it", () => {
  const turn = turnsOf(you("a"), started, step("1", "read", "a"), said("m"), { kind: "pr_changed", pr: { ...pr, status: "ready" }, note: "Opened #1." }, finished).last!;
  assert.deepEqual(clusters(turn), [[["steps", "pr"], ["m"], true]]);
});

test("a stretch stays the same one when the pause before it is over", () => {
  const paused: EventKind = { kind: "paused", window: "", until_ms: 0, auto_resume: true, tries_again: false };
  const before: EventKind[] = [you("a"), started, said("m"), step("1", "read", "a"), paused];
  const keys = (...events: EventKind[]) => stretches(turnsOf(...before, ...events).last!).map(({ key }) => key);
  assert.equal(keys()[1], keys({ kind: "resumed" }, started, step("2", "read", "b"))[1]);
});

test("what it made is below what it said once a turn is over", () => {
  const made: EventKind = { kind: "shown", content: [image], by: "show" };
  const over = turnsOf(you("a"), started, made, replied("r"), said("m"), finished).last!;
  assert.deepEqual(is(shown(over)), ["message", "reply", "said", "gallery"]);
});

const offered: EventKind = { kind: "asked", id: "o", question: "Start “Fix the footer” in its own thread?", choices: ["New thread", "Do it here"], pick: null, offer: { title: "Fix the footer", prompt: "Fix it" } };
test("an answer from a thread says which, waiting and heard, and is never yours", () => {
  const from = { thread: "parent", title: "Parent" };
  const theirs: EventKind = { kind: "answered", id: "q", answer: "A", device: "phone", from };
  const its = ({ from: whose, sender, answers }: Pick<ItemOf<"message"> | Queued, "from" | "sender" | "answers">) => [whose, sender, answers?.question, answers?.device];
  const heard = lead(turnsOf(started, asked, finished, theirs, started).all[1]!)[0] as ItemOf<"message">;
  assert.deepEqual(its(heard), ["thread", from, "Which?", null]);
  const [waiting] = turnsOf(started, asked, finished, { ...theirs, queued: true }).queue;
  assert.deepEqual(its(waiting!), ["thread", from, "Which?", null]);
});

const chose = (choice: string): EventKind => ({ kind: "answered", id: "o", answer: choice, device: "phone" });

test("a task that got its own thread leaves a line, and no message for this one", () => {
  const turns = turnsOf(you("a"), started, offered, finished, chose("New thread"), { kind: "thread_split_off", thread: "t", title: "Fix the footer" });
  assert.equal(turns.question, null);
  assert.equal(turns.all.length, 1);
  assert.deepEqual(is(shown(turns.last!)), ["message", "question", "contact"]);
  const line = only(turns.last!.items, "contact");
  assert.deepEqual([line.did, line.thread, line.title, line.project], ["started", "t", "Fix the footer", undefined]);
});

test("a task for another project says which, on its card and once it started", () => {
  const project = { id: "p", name: "web" };
  const split: EventKind = { kind: "thread_split_off", thread: "t", title: "Fix the footer", project };
  const turns = turnsOf(you("a"), started, { ...suggested("x"), project } as EventKind, offered, finished, chose("New thread"), split);
  assert.equal(only(turns.last!.items, "contact").project, "web");
  assert.equal(only(turns.last!.items, "suggestions").all[0]!.project?.name, "web");
});

test("a task to do here is an answer like any other", () => {
  const { all } = turnsOf(you("a"), started, offered, finished, chose("Do it here"), started);
  assert.deepEqual(is(all[1]!.items), ["message"]);
});

const suggested = (id: string): EventKind => ({ kind: "suggested", id, title: `Title ${id}`, why: "It's broken.", prompt: "Fix it" });

test("suggestions share a card, below what the agent said", () => {
  const turn = turnsOf(you("a"), started, suggested("x"), step("1", "read", "a"), suggested("y"), said("m"), finished).last!;
  assert.deepEqual(is(shown(turn)), ["message", "said", "suggestions"]);
  assert.deepEqual(only(turn.items, "suggestions").all.map(({ id }) => id), ["x", "y"]);
});

test("a started suggestion links to its thread, and one that's settled goes", () => {
  const before = [you("a"), started, suggested("x"), suggested("y"), said("m"), finished];
  const start: EventKind = { kind: "suggestion_over", id: "x", end: "started", thread: "t" };
  const later = [you("b"), started, start, { kind: "suggestion_over", id: "y", end: "dismissed" } as const];
  const { all } = turnsOf(...before, ...later);
  assert.deepEqual(only(all[0]!.items, "suggestions").all.map(({ id, started }) => [id, started]), [["x", "t"]]);
  const none = turnsOf(...before, { kind: "suggestion_over", id: "x", end: "here" }, { kind: "suggestion_over", id: "y", end: "withdrawn" }).last!;
  assert.deepEqual(is(shown(none)), ["message", "said"]);
});

test("a suggested subthread keeps its flag and records its start time when started", () => {
  const sub: EventKind = { kind: "suggested", id: "x", title: "Title x", why: "Why x", prompt: "Prompt x", subthread: true };
  const turns = reduced([
    { seq: 1, at_ms: 1_000, ...you("a") },
    { seq: 2, at_ms: 1_000, ...started },
    { seq: 3, at_ms: 2_000, ...sub },
    { seq: 4, at_ms: 3_000, ...finished },
    { seq: 5, at_ms: 50_000, kind: "suggestion_over", id: "x", end: "started", thread: "t", subthread: true },
    { seq: 6, at_ms: 65_000, kind: "subthread_finished", thread: "t", title: "Title x", summary: "Done.", end: "finished" },
  ]);
  assert.equal(only(turns.all[0]!.items, "suggestions").all[0]!.subthread, true);
  assert.equal(only(turns.last!.items, "subthreads").results[0]!.tookMs, 15_000);
});

test("the work before a question folds, and what the agent said about it stays above it", () => {
  const before: EventKind[] = [you("a"), started, said("l", "Looking."), step("1", "read", "a"), said("m", "It subtracts."), asked];
  const turn = turnsOf(...before).last!;
  assert.deepEqual(shown(turn).map((item) => item.key), ["a", "l", "m", "q"]);
  assert.deepEqual(is(work(turn)), ["steps"]);
  const later = turnsOf(...before, answer, step("2", "read", "b"), said("n")).last!;
  assert.deepEqual(stretches(later).map(({ settled }) => settled), [true, true, true, true, true, false]);
  assert.deepEqual(is(shown(later)), ["message", "said", "said", "question", "message", "said"]);
  const looked = turnsOf(you("a"), started, said("m", "I'll check."), step("1", "read", "a"), asked).last!;
  assert.deepEqual([is(shown(looked)), is(work(looked))], [["message", "said", "question"], ["steps"]]);
});

test("your answer is a message of yours, after all the agent said before you gave it", () => {
  const going: EventKind[] = [you("a"), started, said("m", "It subtracts."), asked, said("n", "I'd go with A."), finished];
  const waits = turnsOf(...going);
  assert.deepEqual(shown(waits.last!).map((item) => item.key), ["a", "m", "q", "n"]);
  const { all } = turnsOf(...going, answer, started, step("1", "read", "a"), said("o"), finished);
  assert.deepEqual(all.map((turn) => shown(turn).map((item) => item.key)), [["a", "m", "q", "n"], ["answer q", "o"]]);
  const { from, content, answers } = lead(all[1]!)[0] as ItemOf<"message">;
  assert.deepEqual([from, content[0]!.block], ["you", { type: "text", text: "A" }]);
  assert.deepEqual([answers?.question, answers?.device], ["Which?", "phone"]);
});

test("an answer waits outside of the conversation until the agent takes it", () => {
  const going: EventKind[] = [you("a"), started, asked, queued("b"), { ...answer, queued: true }, said("n", "I'd go with A.")];
  const turns = turnsOf(...going);
  assert.deepEqual(turns.queue.map(({ id, answers }) => [id, answers?.question]), [["b", undefined], ["q", "Which?"]]);
  assert.equal(turns.question, null);
  assert.deepEqual(shown(turns.last!).map((item) => item.key), ["a", "q", "n"]);
  const taken: EventKind = { kind: "delivered", messages: ["b"], answers: ["q"] };
  const { all, queue } = turnsOf(...going, finished, taken, started);
  assert.deepEqual(queue, []);
  assert.deepEqual(all.map((turn) => shown(turn).map((item) => item.key)), [["a", "q", "n"], ["b", "answer q"]]);
});

test("a turn that went on after your answer is still working", () => {
  const turn = turnsOf(you("a"), started, step("1", "read", "a"), asked, answer).last!;
  assert.deepEqual(stretches(turn).map(({ settled }) => settled), [true, true, false]);
  assert.notEqual(turn.workingSince, null);
  const early = turnsOf(you("a"), started, step("1", "read", "a"), asked, { ...answer, queued: true }).last!;
  assert.deepEqual(stretches(early).map(({ settled }) => settled), [true, false]);
  assert.notEqual(early.workingSince, null);
});

test("each stretch of work has its own time", () => {
  const turn = turnsOf(you("a"), started, step("1", "read", "a"), step("2", "read", "b"), asked, answer, step("3", "read", "c"), said("m"), finished).last!;
  assert.deepEqual(stretches(turn).map(({ workedMs }) => workedMs / MINUTE), [3, 0, 2]);
  assert.equal(new Set(stretches(turn).map(({ key }) => key)).size, 3);
});

test("a batch of messages ends one stretch when taken and leaves the clock running", () => {
  const before = [you("a"), started, said("old"), queued("b"), said("new"), queued("c")];
  assert.deepEqual(shown(turnsOf(...before).last!).map(({ key }) => key), ["a", "old", "new"]);
  const turn = turnsOf(...before, delivered("b", "c")).last!;
  const all = stretches(turn);
  assert.deepEqual(all.map(({ items }) => items.map(({ key }) => key)), [["old"], ["new"], ["b"], ["c"], []]);
  assert.deepEqual(all.slice(0, -1).map(({ settled, workedMs }) => [settled, workedMs / MINUTE]), [[true, 1], [true, 2], [true, 2], [true, 0]]);
  assert.equal(worked(all.at(-1)!, turn, 8 * MINUTE), "Working for 2m 00s");
  const done = turnsOf(...before, delivered("b", "c"), said("once"), finished).last!;
  assert.deepEqual(shown(done).map(({ key }) => key), ["a", "old", "new", "b", "c", "once"]);
});

test("answers survive background updates, a pause and more messages, even in the finished outline", () => {
  const progress = (prefix: string) => Array.from({ length: 12 }, (_, i) => said(`${prefix}${i}`));
  const pause: EventKind = { kind: "paused", window: "5-hour", until_ms: 0, auto_resume: true, tries_again: false };
  const events = log(
    you("start"), started, said("looking"), queued("first"), delivered("first"),
    said("answer1"), ...progress("a"), pause, interrupted, { kind: "resumed" }, started, ...progress("b"),
    queued("second"), delivered("second"), step("s", "read", "a"), said("answer2"), ...progress("c"), said("final"), finished,
  );
  const going = reduced(events.slice(0, -1));
  assert.equal(going.all.length, 1);
  const turn = going.last!;
  const answers = () => stretches(turn).flatMap(({ answer }) => answer?.key ?? []);
  assert.deepEqual(answers(), ["answer1", "answer2"]);
  going.apply(events.at(-1)!);
  assert.deepEqual(answers(), ["answer1", "answer2", "final"]);
  assert.equal(shown(turn).filter((item) => item.is === "said").length, 40);
  assert.equal(turn.workedMs, 47 * MINUTE);
  const short = [...events];
  short[36] = { seq: 37, at_ms: events[36]!.at_ms, kind: "skipped", last: 37, steps: 1, failed: 0 };
  assert.deepEqual(looks(short), looks(events));
});

test("only a person's message during a turn makes the first answer to it as large as the last", () => {
  const after = [said("first"), said("middle"), said("last"), finished];
  const answers = (...events: EventKind[]) => stretches(turnsOf(...events).last!).flatMap(({ answer }) => answer?.key ?? []);
  const large = (...before: EventKind[]) => answers(...before, ...after);
  assert.deepEqual(large(started, queued("lead"), delivered("lead")), ["last"]);
  assert.deepEqual(large(started, step("s", "read", "a"), you("thread", "Hi", { device: null })), ["last"]);
  assert.deepEqual(large(started, said("progress"), you("thread", "Hi", { device: null })), ["last"]);
  assert.deepEqual(large(started, asked, answer), ["last"]);
  assert.deepEqual(large(started, step("s", "read", "a"), you("steer")), ["first", "last"]);
  assert.deepEqual(answers(started, said("start"), you("steer"), said("first"), replied("reply"), said("last"), finished), ["first", "last"]);
  const again = turnsOf(started, replied("before"), you("steer"), said("answer"), said("final"), finished);
  assert.equal(again.last!.answer?.key, "final");
  assert.equal(again.news, 3);
  const quiet = turnsOf(started, said("start"), you("steer"), said("first"), said("last"), hadNothing).last!;
  assert.deepEqual(shown(quiet).map(({ key }) => key), ["start", "steer", "first", "last"]);
});

test("a goal's changes and its end are lines of their own", () => {
  const goal = { id: "a" };
  const over = (end: GoalEnd, note?: string): EventKind => ({ kind: "goal_over", ...goal, end, ...(note && { note }) });
  const lines = (...events: EventKind[]) => turnsOf(you("a"), started, ...events).last!.items.flatMap((item) => (item.is === "note" ? [item.text] : []));
  const set: EventKind = { kind: "goal_set", ...goal, text: "Tests pass" };
  assert.deepEqual(lines(set, { kind: "goal_edited", ...goal, text: "All tests pass" }), ["You changed the goal."]);
  assert.deepEqual(lines(set, over("met", "All 12 pass.")), ["**Goal met.** All 12 pass."]);
  assert.deepEqual(lines(set, over("cleared")), ["You cleared the goal."]);
});

const begin = (thread: string): EventKind => ({ kind: "subthread_started", thread, title: `Title ${thread}` });
const end = (thread: string, summary = "Done.", how: SubthreadEnd = "finished"): EventKind => ({ kind: "subthread_finished", thread, title: `Title ${thread}`, summary, end: how });
const waitFor = (...threads: string[]): EventKind => ({ kind: "waiting", id: "w", for: { what: "threads", threads }, text: "them", until_ms: 0 });
const waitOver: EventKind = { kind: "wait_over", id: "w", end: "happened", note: "They are finished." };
const rows = (list: Item[]) => list.flatMap((item) => (item.is === "subthreads" ? [shownResults(item).map(({ thread, said }) => `${thread} ${said}`.trim())] : []));

const now = (state: SubthreadNow["state"], more: Partial<SubthreadNow> = {}): SubthreadNow => ({ title: "Title", began_ms: 0, state, is_working: state === "working", is_away: false, asks: null, device: null, profile: null, project: null, pr: null, ...more });

test("a subthread folds into the turn work once settled, and leaves a line where it began", () => {
  const of = (...kinds: EventKind[]) => turnsOf(you("a"), started, begin("t"), ...kinds).last!;
  const inWork = (turn: Turn) => stretches(turn).flatMap((stretch) => rows([...stretch.work]));
  assert.deepEqual([inWork(of()), inWork(of(end("t"))), rows(shown(of(said("m"), finished)))], [[], [["t Done."]], []]);
  assert.deepEqual(only(of().items, "contact").did, "began");
  assert.deepEqual(is(shown(of(said("m"), finished))), ["message", "said"]);
});

test("what's still going is what the gateway says, with what needs you first and then the oldest", () => {
  const turns = turnsOf(you("a"), started, begin("s"), said("m"), finished);
  turns.showSubthreads({ a: now("working", { began_ms: 2 }), b: now("working", { began_ms: 1 }), c: now("needs_you", { began_ms: 3 }), d: now("later", { began_ms: 0 }), e: now("quiet"), f: now("unread"), g: now("failed"), h: now("needs_you", { began_ms: 1 }) });
  assert.deepEqual(turns.going.map(({ thread }) => thread), ["h", "c", "d", "b", "a"]);
  turns.showSubthreads({});
  assert.deepEqual(turns.going, []);
});

test("a result of a subthread that began in a turn that isn't here has its name and time", () => {
  const turns = new Turns();
  turns.showSubthreads({ t: now("quiet", { title: "Long ago", began_ms: 0 }) });
  for (const event of log(note("x"), { kind: "subthread_finished", thread: "t", title: "", summary: "Done.", end: "finished" })) turns.apply(event);
  const [result] = only(turns.last!.items, "subthreads").results;
  assert.deepEqual([result!.title, result!.tookMs], ["Long ago", MINUTE]);
});

test("finished and stopped subthreads fold into turn work, while failed and delivered ones stay visible independently", () => {
  const inWork = (turn: Turn) => stretches(turn).flatMap((stretch) => rows([...stretch.work]));
  const after = (how?: SubthreadEnd) => turnsOf(you("a"), started, begin("t"), end("t", "So.", how), said("m"), finished).all[0]!;
  assert.deepEqual([inWork(after()), inWork(after("stopped")), rows(shown(after("failed")))], [[["t So."]], [["t So."]], [["t So."]]]);
  const mixed = turnsOf(
    you("a"),
    started,
    begin("a"),
    begin("b"),
    begin("c"),
    end("a", "Done."),
    { ...end("b", "Report ready."), shown: { at: "1.0", title: "Report", kind: "text" } } as EventKind,
    end("c", "Disk full", "failed"),
    said("m"),
    finished,
  ).all[0]!;
  assert.deepEqual(inWork(mixed), [["a Done."]]);
  assert.deepEqual(rows(shown(mixed)), [["b Report ready.", "c Disk full"]]);
});

test("what a subthread ended on isn't shown while it's asked below", () => {
  const inWork = (turn: Turn) => stretches(turn).flatMap((stretch) => rows([...stretch.work]));
  const says = (state: SubthreadNow["state"]) => {
    const turns = turnsOf(you("a"), started, begin("t"), { ...end("t", "Which?"), waits_for_you: true } as EventKind, finished);
    turns.showSubthreads({ t: now(state) });
    return inWork(turns.last!);
  };
  assert.deepEqual((["needs_you", "quiet", "working"] as const).map(says), [[], [["t Which?"]], [["t Which?"]]]);
});

test("what it told, read or stopped is a line in the work, and reading again adds none", () => {
  const read: EventKind = { kind: "thread_read", thread: "t", title: "T" };
  const told: EventKind = { kind: "thread_told", thread: "t", title: "T", message: "Go on." };
  const turn = turnsOf(you("a"), started, read, read, told, read, { kind: "thread_stopped", thread: "t", title: "T" }, said("m"), finished).last!;
  assert.deepEqual(turn.items.flatMap((item) => (item.is === "contact" ? [item.did] : [])), ["read", "told", "read", "stopped"]);
  assert.deepEqual(is(shown(turn)), ["message", "said"]);
});

test("a message from a thread names it, without the words that tell the agent so", () => {
  const from = { thread: "t", title: 'A "good" one' };
  const words = 'From the thread "A "good" one", not the person:\n\nIs it ready?\n\nI need it.';
  const message = only(items(you("a", words, { device: null, from })), "message");
  assert.deepEqual([message.sender, message.content[0]!.block], [from, { type: "text", text: "Is it ready?\n\nI need it." }]);
  const elsewhere = 'From the thread "A "good" one" in the project web, not the person. To answer, use thread_send with meh://thread/t.\n\nWhich port?\n\nI need it.';
  const its = only(items(you("a", elsewhere, { device: null, from })), "message");
  assert.deepEqual(its.content[0]!.block, { type: "text", text: "Which port?\n\nI need it." });
  const queue = turnsOf(started, you("a", words, { device: null, from, queued: true }), { kind: "message_edited", id: "a", content: [{ type: "text", text: "Is it?\n\nYes?" }] }).queue;
  assert.deepEqual(queue[0]!.content, [{ type: "text", text: "Is it?\n\nYes?" }]);
});

test("files sent with a message are kept with it, also those a subthread began with", () => {
  const file: Block = { type: "resource_link", uri: "file:///w/app.bin", name: "app.bin", bytes: 5 };
  const from = { thread: "t", title: "T" };
  const heard = only(items({ kind: "user_message", id: "a", device: null, from, content: [file, { type: "text", text: 'From the thread "T", not the person:\n\nTry it.' }] }), "message");
  assert.deepEqual(heard.content.map(({ block }) => block), [file, { type: "text", text: "Try it." }]);
  const turn = turnsOf(you("a"), started, { kind: "subthread_started", thread: "s", title: "S", files: [file] }, begin("u"), { kind: "thread_told", thread: "s", title: "S", message: "And this.", files: [file] }).last!;
  assert.deepEqual(turn.items.flatMap((item) => (item.is === "contact" ? [[item.did, item.files]] : [])), [["began", [file]], ["began", []], ["told", [file]]]);
});

test("results that come together are one card", () => {
  assert.deepEqual(rows(items(you("a"), started, begin("s"), begin("t"), begin("u"), end("s"), end("t"), step("1", "read", "a"), end("u"))), [["s Done.", "t Done."], ["u Done."]]);
});

test("a result is where it came in, and a newer one right after it takes its place", () => {
  const before = [you("a"), started, begin("s"), begin("t"), said("m"), finished, end("s", "First.")];
  assert.deepEqual(turnsOf(...before).all.map((turn) => rows(shown(turn))), [[], [["s First."]]]);
  const { all } = turnsOf(...before, end("t", "Second.", "failed"), end("t", "Again.", "failed"));
  assert.deepEqual(all.map((turn) => rows(shown(turn))), [[], [["s First.", "t Again."]]]);
  assert.deepEqual(made(all[0]!), []);
  const later = turnsOf(...before, started, said("n"), finished, end("s", "Better."));
  assert.deepEqual(later.all.map((turn) => rows(shown(turn))), [[], [["s First."]], [["s Better."]]]);
});

test("a result that ends a wait is what the next turn starts with, and says it all", () => {
  const before = [you("a"), started, begin("s"), begin("t"), waitFor("s", "t"), said("m"), finished];
  const woken = turnsOf(...before, end("s"), end("t"), waitOver, started, begin("u"), said("n"), finished).last!;
  assert.deepEqual(is(lead(woken)), ["subthreads"]);
  assert.deepEqual(rows(woken.items), [["s Done.", "t Done."]]);
  const nothing = turnsOf(...before, end("s"), end("t"), waitOver, started, said("n", "Nothing for you."), hadNothing).last!;
  assert.deepEqual([nothing.quiet, is(shown(nothing))], [true, ["subthreads"]]);
  assert.deepEqual(is(turnsOf(...before, end("s"), waitOver).last!.items), ["subthreads", "waited"]);
});

test("what a wait was for is said once, whichever is heard first", () => {
  const before = [you("a"), started, begin("s"), waitFor("s"), said("m"), finished];
  for (const news of [[end("s"), waitOver], [waitOver, end("s")]]) {
    const { last } = turnsOf(...before, ...news, yourTurn);
    assert.deepEqual([is(last!.items), rows(last!.items)], [["subthreads", "yourTurn"], [["s Done."]]]);
  }
  const asks = turnsOf(...before, waitOver, end("u"), yourTurn).last!;
  assert.deepEqual(is(asks.items), ["waited", "subthreads", "yourTurn"]);
});

test("a thread that waits for you says so once, below all that came since", () => {
  const from = { thread: "t", title: "T" };
  const told = (id: string): EventKind[] => [you(id, "Look.", { device: null, from, queued: true }), delivered(id), yourTurn];
  const before = [you("a"), started, begin("s"), begin("t"), said("m"), finished, end("s"), yourTurn];
  const { all } = turnsOf(...before, ...told("b"), ...told("c"), end("t"), news("Opened."));
  assert.deepEqual(all.slice(1).map((turn) => is(turn.items)), [["subthreads"], ["message", "message", "subthreads", "pr", "yourTurn"]]);
  const joined = turnsOf(...before, end("t")).last!;
  assert.deepEqual(rows(joined.items), [["s Done.", "t Done."]]);
});

test("once a thread goes on, nothing says that it waited for you", () => {
  const before = [you("a"), started, said("m"), finished, yourTurn];
  assert.deepEqual(turnsOf(...before, you("b"), started, said("n"), finished).all.map((turn) => is(turn.items)), [["message", "said"], ["message", "said"]]);
  assert.deepEqual(is(turnsOf(...before, { kind: "archived", why: "merged" }).last!.items), ["note"]);
  const isDone = (why: Archived) => turnsOf(...before, { kind: "archived", why }).last!.items.some((item) => item.is === "note" && item.mark === "done");
  const by = { thread: "p", title: "Parent" };
  const byAThread = turnsOf(...before, { kind: "archived", why: "by_thread", by }).last!.items;
  assert.deepEqual(only(byAThread, "note"), { ...only(byAThread, "note"), text: "Archived by", by });
  assert.deepEqual([isDone("merged"), isDone("closed"), isDone("by_hand")], [true, false, false]);
});

test("a mid-turn reply stays visible and a later final message becomes the answer", () => {
  const turn = turnsOf(you("a"), started, step("1", "read", "a"), replied("r"), said("m", "Done."), finished).last!;
  assert.equal(turn.answer?.key, "m");
  assert.deepEqual(shown(turn).map((item) => item.key), ["a", "r", "m"]);
  const trailing = turnsOf(you("a"), started, step("1", "read", "a"), replied("r"), { kind: "pr_changed", pr: { ...pr, status: "ready" }, note: "Opened #1." }, finished).last!;
  assert.deepEqual(clusters(trailing), [[["steps", "pr"], ["r"], true]]);
  const cut = turnsOf(you("a"), started, replied("r"));
  cut.hear({ live: "text", message: "m", append: "Draft" }, MINUTE);
  cut.apply({ seq: 4, at_ms: MINUTE * 2, ...interrupted } as Event);
  assert.equal(cut.last!.answer?.key, "r");
});

test("a stopped turn can be resumed until the thread goes on", () => {
  const stopped = [you("a"), started, step("1", "read", "a"), interrupted];
  const canResume = (...events: EventKind[]) => turnsOf(...stopped, ...events).all.map((turn) => turn.end?.is === "stopped" && turn.end.canResume);
  assert.deepEqual(canResume(), [true]);
  assert.deepEqual(canResume({ kind: "note", text: "Something else." }), [true, false]);
  assert.deepEqual(canResume(you("b")), [false, false]);
  assert.deepEqual(canResume(started), [false, false]);
  assert.deepEqual(canResume(you("b"), started, interrupted), [false, true]);
});

test("a turn you interrupt with a message goes on as the same turn, and stops only if the message doesn't go", () => {
  const goesOn: EventKind = { ...interrupted, goes_on: true };
  const running = step("1", "run", "make", { status: "running" });
  const before = [you("a"), started, said("m"), running, queued("b"), goesOn];
  const waits = turnsOf(...before);
  assert.deepEqual([waits.all.length, waits.last!.state, waits.isReading], [1, "running", false]);
  assert.equal(only(waits.last!.items, "steps").steps[0]!.cutOff, true);
  const read = turnsOf(...before, started, delivered("b"), said("n"), finished);
  assert.deepEqual(read.all.map((turn) => is(turn.items)), [["message", "said", "steps", "message", "said"]]);
  const removed = turnsOf(...before, { kind: "message_removed", id: "b" }, interrupted);
  assert.deepEqual(removed.all.map((turn) => is(turn.items)), [["message", "said", "steps", "stopped"]]);
  assert.equal(only(removed.last!.items, "stopped").canResume, true);
});

test("a turn that starts with a message it hasn't read is there once it has, or once it does something", () => {
  const before = [you("a"), started, queued("b"), said("m"), finished, started];
  const keys = (...events: EventKind[]) => turnsOf(...before, ...events).all.map((turn) => turn.items.map(({ is }) => is));
  const old = ["message", "said"];
  assert.equal(turnsOf(...before).isReading, true);
  assert.deepEqual(keys(), [old]);
  assert.deepEqual(keys({ kind: "renamed", title: "B" }, { kind: "message_edited", id: "b", content: [] }), [old]);
  assert.deepEqual(keys(delivered("b")), [old, ["message"]]);
  assert.deepEqual(keys(step("1", "read", "a")), [old, ["steps"]]);
  assert.deepEqual(keys({ kind: "message_removed", id: "b" }), [old, []]);
  const read = turnsOf(...before, delivered("b")).last!;
  assert.deepEqual([read.state, read.begun, read.leadCount, read.workingSince], ["running", true, 1, 5 * MINUTE]);
});

test("what the agent said before it was stopped is its answer only if it did nothing after", () => {
  const answers = (turn: Turn) => stretches(turn).flatMap(({ answer }) => answer?.key ?? []);
  const looked = turnsOf(you("a"), started, said("m", "Let me look."), step("1", "read", "a"), interrupted);
  assert.deepEqual([is(shown(looked.last!)), is(work(looked.last!))], [["message", "said", "stopped"], ["steps"]]);
  const told = turnsOf(you("a"), started, step("1", "read", "a"), said("m", "It subtracts."), interrupted);
  assert.deepEqual([is(shown(told.last!)), is(work(told.last!))], [["message", "said", "stopped"], ["steps"]]);
  assert.deepEqual([looked, told].map(({ last }) => answers(last!)), [[], ["m"]]);
  assert.deepEqual([looked.news, told.news], [1, 2]);
});

test("every reply shows, in the order they were sent", () => {
  const turn = turnsOf(you("a"), started, replied("r", "Looking into it."), step("1", "read", "a"), replied("s"), finished).last!;
  assert.deepEqual(shown(turn).map((item) => item.key), ["a", "r", "s"]);
});

test("getting its folder ready and working are one turn", () => {
  const { all } = turnsOf(you("a"), started, note("Made a worktree."), started, said("m"), finished);
  assert.equal(all.length, 1);
  assert.equal(all[0]!.workedMs, 4 * MINUTE);
});

test("a turn that couldn't start still says why", () => {
  const turn = turnsOf(you("a", "Go", { queued: true }), delivered("a"), failed).last!;
  assert.equal(turn.state, "done");
  assert.deepEqual(is(shown(turn)), ["message", "failed"]);
  assert.equal(only(turn.items, "failed").error, "No.");
});

test("what you need is never in the work: questions, failures, news to act on, messages, images and files", () => {
  const turn = turnsOf(
    you("a"), started, step("1", "run", "x", { result: [image] }), asked, answer, you("b", "Also this"),
    { kind: "subthread_started", thread: "t", title: "T" }, { kind: "shown", content: [image, file], by: "show" }, news("Checks failed."),
    note("Something to know."), said("m"), failed,
  ).last!;
  assert.deepEqual(is(shown(turn)), ["message", "question", "message", "message", "pr", "note", "said", "gallery", "card", "failed"]);
});

test("messages an agent hears once its turn has begun still start that turn", () => {
  const going = [you("a"), started, said("l"), finished, queued("b"), { ...asked, id: "p" }, { ...answer, id: "p", queued: true }] as EventKind[];
  const { all } = turnsOf(...going, started, { kind: "delivered", messages: ["b"], answers: ["p"] }, said("m"), finished);
  assert.deepEqual(lead(all.at(-1)!).map((item) => item.key), ["b", "answer p"]);
  const later = turnsOf(you("a"), started, step("1", "read", "a"), queued("b"), delivered("b"), said("m"), finished).last!;
  assert.deepEqual(lead(later).map((item) => item.key), ["a"]);
});

test("a queued message can be changed and removed, and then it was never there", () => {
  const edit: EventKind = { kind: "message_edited", id: "b", content: [{ type: "text", text: "Better" }] };
  const turns = turnsOf(you("a"), started, queued("b"), queued("c"), edit, { kind: "message_removed", id: "c" });
  assert.deepEqual(turns.queue.map((one) => one.content), [[{ type: "text", text: "Better" }]]);
  assert.equal(turns.queue[0]!.seq, 5);
});

test("a queued message moves in front of another, or to the end, and is taken in that order", () => {
  const move = (id: string, before?: string): EventKind => ({ kind: "message_moved", id, before });
  const turns = turnsOf(you("a"), started, queued("b"), queued("c"), queued("d"), move("d", "b"), move("b"), move("gone", "c"), move("c", "c"));
  assert.deepEqual(turns.queue.map((one) => one.id), ["d", "c", "b"]);
  const [taken] = log(...Array(10).fill(started), delivered("b", "c", "d")).slice(10);
  turns.apply(taken!);
  assert.deepEqual(turns.last!.items.map((item) => item.key), ["a", "d", "c", "b"]);
});

const planned: EventKind[] = [you("a"), started, plan("doing", "pending"), step("1", "read", "a"), plan("done", "doing"), said("m")];
const goingPlan = (turn: Turn) => stretches(turn).at(-1)!.plan?.items.map((item) => item.status);

test("a plan is one card, at the end until all of it is done", () => {
  const going = turnsOf(...planned).last!;
  assert.deepEqual(goingPlan(going), ["done", "doing"]);
  assert.deepEqual(is(shown(going)), ["message", "said"]);
  const done = turnsOf(...planned, plan("done", "done")).last!;
  assert.equal(goingPlan(done), undefined);
  assert.deepEqual(is(shown(done)), ["message", "said"]);
  assert.deepEqual(is(work(done)).toSorted(), ["plan", "steps"]);
  assert.deepEqual(goingPlan(turnsOf(...planned, plan("done", "done"), plan("done", "done", "doing")).last!), ["done", "done", "doing"]);
});

test("a plan goes with the rest of the work once the turn is over, finished or not", () => {
  for (const end of [finished, interrupted]) {
    const over = turnsOf(...planned, end).last!;
    assert.equal(goingPlan(over), undefined);
    assert.ok(is(work(over)).includes("plan"));
  }
});

test("a plan waits in the work while you're asked something, and is back once you answer", () => {
  const waits = turnsOf(...planned, asked).last!;
  assert.equal(goingPlan(waits), undefined);
  assert.ok(is(work(waits)).includes("plan"));
  const goesOn = turnsOf(...planned, asked, answer).last!;
  assert.deepEqual(goingPlan(goesOn), ["done", "doing"]);
  assert.ok(!is(work(goesOn)).includes("plan"));
});

test("steps in a row are one line, and anything the agent says splits it", () => {
  assert.deepEqual(is(items(step("1", "read", "a"), step("2", "read", "b"))), ["steps"]);
  assert.deepEqual(is(items(step("1", "read", "a"), said("m"), step("2", "read", "b"))), ["steps", "said", "steps"]);
  assert.deepEqual(is(items(step("1", "read", "a"), { kind: "renamed", title: "x" }, step("2", "read", "b"))), ["steps"]);
});

test("a step's later event replaces it where it was", () => {
  const list = items(step("1", "run", "ls", { status: "running" }), said("m"), step("1", "run", "ls"));
  assert.deepEqual(is(list), ["steps", "said"]);
  const [ls, ...more] = only(list, "steps").steps;
  assert.deepEqual([ls!.status, ls!.took, more.length], ["done", 2 * MINUTE, 0]);
});

test("a helper's steps are in the step that started it, under its name", () => {
  const starts = step("t", "other", "Find callers", { status: "running" });
  const own = (id: string, helper: string) => step(id, "read", id, { helper });
  const tree = (steps: PlacedStep[]): unknown[] => steps.map(({ id, status, its }) => (its.length ? [id, status, tree(its)] : id));
  const [group, ...more] = items(starts, own("1", "t"), step("2", "read", "b"), own("3", "t"), own("4", "3"), step("t", "other", "Find callers"));
  assert.equal(more.length, 0);
  assert.deepEqual(group?.is === "steps" && tree(group.steps), [["t", "done", ["1", ["3", "done", ["4"]]]], "2"]);
});

test("pictures are in the order they were opened, whoever opened them", () => {
  const seen = (id: string, more: Partial<Step> = {}) => step(id, "read", id, { result: [image], ...more });
  const turn = turnsOf(you("a"), started, step("t", "other", "Look at both", { status: "running" }), seen("1"), seen("2", { helper: "t" }), seen("3")).last!;
  assert.deepEqual(seenIn(turn), [[4, 5, 6].map((seq) => ({ seq, index: 0 }))]);
});

test("what a helper does in a later turn is there, under its name", () => {
  const turns = turnsOf(you("a"), started, step("t", "other", "Find callers"), behind("t"), finished, you("b"), started, step("1", "read", "a", { helper: "t" }));
  const group = only(turns.last!.items, "steps");
  assert.deepEqual([group.helper, group.name, group.steps.map(({ id }) => id)], ["t", "Find callers", ["1"]]);
});

test("steps of a helper that nothing here started are a line of their own", () => {
  const list = items(step("1", "read", "a", { helper: "Find callers" }), step("2", "read", "b"), step("3", "read", "c", { helper: "Find callers" }));
  assert.deepEqual(list.map((item) => item.is === "steps" && [item.helper, item.steps.length]), [["Find callers", 2], [null, 1]]);
});

test("picking a model and then its effort is one switch", () => {
  const pick = (model: string, effort?: string): EventKind => ({ kind: "model_changed", choice: effort ? { model, effort } : { model } });
  assert.deepEqual(is(items(pick("a"), pick("a", "high"), step("1", "read", "a"), pick("b"))), ["model", "steps", "model"]);
  assert.equal(only(items(pick("a"), pick("a", "high")), "model").choice.effort, "high");
});

test("images an agent shows are one gallery, and what its steps return is with them", () => {
  const seen = (id: string) => step(id, "run", "bench", { result: [{ type: "text", text: "ok" }, image, file] });
  const show: EventKind = { kind: "shown", content: [image], by: "show" };
  const turn = turnsOf(you("a"), started, seen("1"), step("2", "read", "a"), show, seen("3"), said("m"), seen("4"), show, said("n"), finished).last!;
  const refs = (list: Item[]) => list.flatMap((item) => (item.is === "gallery" ? [item.pictures.map(({ ref }) => ref)] : []));
  assert.deepEqual(is(shown(turn)), ["message", "said", "said", "card", "gallery", "card", "card"]);
  assert.deepEqual(refs(shown(turn)), [[{ seq: 5, index: 0 }, { seq: 9, index: 0 }]]);
  assert.deepEqual(is(work(turn)), ["steps", "steps"]);
  assert.deepEqual(seenIn(turn), [[{ seq: 3, index: 1 }, { seq: 6, index: 1 }], [{ seq: 8, index: 1 }]]);
});

test("an image points at the event that has its content now", () => {
  const list = items(step("1", "run", "x", { status: "running", result: [image] }), step("1", "run", "x", { result: [image] }));
  assert.deepEqual(only(list, "steps").steps.map(({ pictures }) => pictures.map(({ ref }) => ref)), [[{ seq: 2, index: 0 }]]);
});

test("a question nobody can answer any more isn't left open", () => {
  const last = (...events: EventKind[]) => {
    const turns = turnsOf(started, asked, ...events);
    assert.equal(turns.question, null);
    return only(turns.all.flatMap((turn) => turn.items), "question").state;
  };
  assert.equal(last(interrupted), "dropped");
  assert.equal(last(finished, you("m"), started), "dropped");
  assert.equal(last(finished, { kind: "archived", why: "by_hand" }), "dropped");
});

test("a question asked before your message was read becomes a line above it", () => {
  const withdrawn: EventKind = { kind: "question_withdrawn", id: "q", question: "Which?" };
  const between = turnsOf(you("a"), started, said("l"), queued("b"), finished, started, withdrawn, delivered("b"), said("m"), finished);
  assert.equal(between.question, null);
  assert.deepEqual(between.all.map((turn) => is(shown(turn))), [["message", "said", "question"], ["message", "said"]]);
  assert.deepEqual(lead(between.all[1]!).map((item) => item.key), ["b"]);
  const midTurn = turnsOf(you("a"), started, said("l"), queued("b"), withdrawn, delivered("b"), said("m"), finished);
  assert.deepEqual(is(shown(midTurn.last!)), ["message", "said", "question", "message", "said"]);
  const seen = turnsOf(you("a"), started, queued("b"), asked, finished, started, withdrawn, delivered("b"));
  assert.equal(seen.question, null);
  assert.equal(only(seen.all.flatMap((turn) => turn.items), "question").state, "withdrawn");
});

test("a question you dismissed becomes a line, also before its device knows", () => {
  const dismissed: EventKind = { kind: "question_withdrawn", id: "q", question: "Which?", dismissed: true };
  const its = (turns: Turns) => only(turns.all.flatMap((turn) => turn.items), "question").state;
  const over = turnsOf(started, asked, finished, dismissed);
  assert.deepEqual([over.question, its(over)], [null, "dismissed"]);

  const waits = turnsOf(started, asked, finished);
  waits.showDismissed(true);
  assert.deepEqual([waits.question, its(waits)], [null, "dismissed"]);
  waits.showDismissed(false);
  assert.deepEqual([waits.question?.item.id, its(waits)], ["q", "open"], "it was refused");

  const goesOn = turnsOf(started, asked, dismissed).last!;
  assert.equal(goesOn.state, "running");
  assert.notEqual(goesOn.workingSince, null, "it held its turn, and goes on");
});

test("only a message of yours closes a question", () => {
  const news = you("b", "Done.", { device: null });
  assert.equal(turnsOf(started, asked, finished, news, started).question?.item.id, "q");
});

test("a question asked just before finishing stays open", () => {
  assert.equal(only(items(started, asked, finished, answer, started), "question").state, "answered");
});

const secretAsked: EventKind = { kind: "secret_asked", id: "k", name: "API_KEY", why: "To test.", minutes: 60 };
const secretGiven: EventKind = { kind: "secret_given", id: "k", name: "API_KEY", device: "phone", path: "/files/secrets/API_KEY", until_ms: 90 * MINUTE };
const secretDeclined: EventKind = { kind: "secret_declined", id: "k", name: "API_KEY", device: "phone" };

test("a key you're asked for stays one line where it was asked", () => {
  const open = turnsOf(you("a"), started, said("m"), secretAsked, finished);
  assert.deepEqual([open.question, open.secret?.item.id], [null, "k"]);
  for (const [told, state, path] of [[secretGiven, "given", "/files/secrets/API_KEY"], [secretDeclined, "declined", null]] as const) {
    const turns = turnsOf(you("a"), started, said("m"), secretAsked, finished, told, started, said("n"));
    assert.equal(turns.secret, null);
    assert.deepEqual(turns.all.map((turn) => is(shown(turn))), [["message", "said", "secret"], ["said"]]);
    const line = only(turns.all[0]!.items, "secret");
    assert.deepEqual([line.state, line.path, line.device], [state, path, "phone"]);
  }
});

test("a key nobody can give any more isn't left open", () => {
  const last = (...events: EventKind[]) => {
    const turns = turnsOf(you("a"), started, secretAsked, ...events);
    assert.equal(turns.secret, null);
    return only(turns.all.flatMap((turn) => turn.items), "secret").state;
  };
  assert.equal(last(interrupted), "dropped");
  assert.equal(last(finished, you("m"), started), "dropped");
  assert.equal(last(finished, { kind: "archived", why: "by_hand" }), "dropped");
  assert.equal(last(finished, { kind: "secret_withdrawn", id: "k", name: "API_KEY" }), "withdrawn");
});

test("archiving forgets a key, and restoring doesn't bring it back", () => {
  const archived: EventKind = { kind: "archived", why: "by_hand" };
  const gone = (...events: EventKind[]) => only(items(you("a"), started, secretAsked, finished, ...events), "secret").gone;
  assert.equal(gone(secretGiven), null);
  assert.equal(gone(secretGiven, archived), "archived");
  assert.equal(gone(secretGiven, archived, { kind: "restored" }), "archived");
  assert.equal(gone({ ...secretGiven, until_ms: 0 }, archived), null, "it had expired before");
});

test("a newer key replaces only the one with its name", () => {
  const gives = (id: string, name: string): EventKind[] => [started, { ...secretAsked, id, name }, finished, { ...secretGiven, id, name }];
  const all = items(you("a"), ...gives("k", "API_KEY"), ...gives("l", "OTHER"), ...gives("m", "API_KEY"));
  const secrets = all.flatMap((item) => (item.is === "secret" ? [[item.id, item.gone]] : []));
  assert.deepEqual(secrets, [["k", "replaced"], ["l", null], ["m", null]]);
});

test("a limit pauses a turn, and it goes on as the same one", () => {
  const pause: EventKind = { kind: "paused", window: "5-hour", until_ms: 0, auto_resume: true, tries_again: false };
  const going: EventKind[] = [you("a"), started, step("1", "run", "x", { status: "running" }), pause, interrupted];
  const turn = turnsOf(...going).last!;
  assert.equal(turn.state, "paused");
  assert.equal(only(turn.items, "steps").steps[0]!.cutOff, true);
  const { all } = turnsOf(...going, { kind: "resumed" }, started, said("m"), finished);
  assert.equal(all.length, 1);
  assert.equal(only(all[0]!.items, "pause").resumed, 5 * MINUTE);
  assert.deepEqual(is(shown(all[0]!)), ["message", "said"]);
});

test("a turn that was cut off goes on as the same one, without an end between", () => {
  const cutOff: EventKind = { kind: "paused", window: "", until_ms: 0, auto_resume: true, tries_again: false, cut_off: "meh" };
  const going: EventKind[] = [you("a"), started, step("1", "run", "x", { status: "running" }), cutOff];
  const turn = turnsOf(...going).last!;
  assert.equal(turn.state, "paused");
  assert.equal(only(turn.items, "pause").cutOff, "meh");
  assert.equal(only(turn.items, "steps").steps[0]!.cutOff, true);
  const { all } = turnsOf(...going, { kind: "resumed" }, started, said("m"), finished);
  assert.equal(all.length, 1);
  assert.equal(all[0]!.state, "done");
});

test("a dead sign-in holds the turn, which goes on as the same one", () => {
  const needed: EventKind = { kind: "sign_in_needed", text: "Sign in to Claude on linux-02 again", told: false };
  const going: EventKind[] = [you("a"), started, needed, interrupted];
  const turn = turnsOf(...going).last!;
  assert.equal(turn.state, "paused");
  assert.equal(only(turn.items, "pause").signIn, "Sign in to Claude on linux-02 again");
  const { all } = turnsOf(...going, { kind: "resumed" }, started, said("m"), finished);
  assert.equal(all.length, 1);
  assert.equal(only(all[0]!.items, "pause").over, true);
});

test("archiving ends a pause, and a message after that begins another turn", () => {
  const pause: EventKind = { kind: "paused", window: "5-hour", until_ms: 0, auto_resume: true, tries_again: false };
  const archived = [you("a"), started, pause, interrupted, { kind: "archived", why: "by_hand" }] satisfies EventKind[];
  const { all } = turnsOf(...archived);
  const { over, resumed } = only(all[0]!.items, "pause");
  assert.deepEqual([all[0]!.state, over, resumed], ["done", true, null]);
  assert.deepEqual(all.map((turn) => is(shown(turn))), [["message", "pause"], ["note"]], "why it ended is still there");
  const { last } = turnsOf(...archived, { kind: "restored" }, you("b"), started);
  assert.deepEqual([last!.state, only(last!.items, "message").key], ["running", "b"]);
});

test("tries that hit the limit again stay one pause", () => {
  const out: EventKind[] = [{ kind: "paused", window: "", until_ms: 0, auto_resume: true, tries_again: true }, interrupted];
  const again: EventKind[] = [{ kind: "resumed" }, started, ...out];
  const { all, last } = turnsOf(you("a"), started, ...out, ...again, ...again);
  assert.equal(all.length, 1);
  assert.equal(last!.state, "paused");
  assert.deepEqual(is(last!.items), ["message", "pause"]);
  const pause = only(last!.items, "pause");
  assert.deepEqual([pause.at, pause.over, pause.resumed], [2 * MINUTE, false, null]);
  assert.deepEqual(is(items(started, ...out, { kind: "resumed" }, started, said("m"), ...out)), ["pause", "said", "pause"]);
});

test("don't resume keeps the pause and the limit's name", () => {
  const pause: EventKind = { kind: "paused", window: "5-hour", until_ms: 0, auto_resume: true, tries_again: false };
  const list = items(started, pause, interrupted, { ...pause, window: "", auto_resume: false });
  assert.deepEqual(is(list), ["pause"]);
  const { window, auto } = only(list, "pause");
  assert.deepEqual([window, auto], ["5-hour", false]);
});

test("a thread that's stopped before its turn began says so, and can go on", () => {
  assert.deepEqual(is(shown(turnsOf(you("a"), interrupted).last!)), ["message", "stopped"]);
  const woken = turnsOf(you("a"), started, said("m", "Done."), finished, { kind: "note", text: "The checks failed." }, interrupted);
  assert.equal(woken.last!.items.at(-1)!.is, "stopped");
});

test("a long plan is what's being done and what's next, in its order", () => {
  const item = (...status: ("pending" | "doing" | "done")[]) => only(turnsOf(you("a"), started, plan(...status)).last!.items, "plan").items;
  const near = (...status: ("pending" | "doing" | "done")[]) => {
    const all = item(...status);
    const first = nextInPlan(all, 4);
    return [first.map(({ text }) => text.slice(5)).join(""), restOfPlan(all, first)];
  };
  assert.deepEqual(near("done", "done", "doing", "pending", "pending", "pending", "pending"), ["3456", "2 done, 1 more"]);
  assert.deepEqual(near("done", "pending", "done", "pending", "doing", "doing", "pending"), ["2456", "2 done, 1 more"]);
  assert.deepEqual(near("done", "done", "done", "done", "done", "doing"), ["3456", "2 done"]);
});

test("only the latest pull request event can be acted on, until somebody starts on it", () => {
  assert.deepEqual(items(news("a"), news("b")).map((item) => item.is === "pr" && item.canAct), [false, true]);
  assert.equal(only(items(news("a"), started), "pr").canAct, false);
});

test("a turn's pull request is the latest that's known about it", () => {
  const edit = step("1", "edit", "a", { files: [{ path: "a", added: 2, removed: 1 }] });
  const turns = turnsOf(you("a"), started, edit, said("m"), finished, { kind: "pr_changed", pr: { ...pr, checks: "passing", status: "ready" }, note: "Checks pass." });
  assert.equal(turns.all[0]!.pr?.checks, "passing");
  assert.deepEqual([...turns.all[0]!.files], [["a", { added: 2, removed: 1 }]]);
});

const edited = (id: string): EventKind[] => [you(id), started, step(id, "edit", "a", { files: [{ path: "a", added: 2, removed: 1 }] }), said(`m${id}`), finished];
const madeOf = (title: string, ...names: string[]): Made => ({ names, title, icon: "git-merge", tone: "merged", says: "", more: null, facts: [], link: names[0]! });
const cardsOf = (turns: Turns) => turns.all.filter((turn) => turn.pr).map((turn) => [turn.pr!.number, turn.passedPrOn, turn.card?.title ?? null]);
const secondPr = (change: object, note = ""): EventKind => ({ kind: "pr_changed", pr: { ...pr, number: 2, url: "https://github.com/acme/api/pull/2", ...change }, note });

test("only the newest turn with a pull request has its card", () => {
  const turns = turnsOf(...edited("1"), news("Opened."), ...edited("2"), you("3"), started, said("m3"), finished);
  assert.deepEqual(cardsOf(turns), [[pr.number, true, null], [pr.number, false, null]]);
  turns.showMade([madeOf("Fix it", pr.url)]);
  assert.deepEqual(cardsOf(turns), [[pr.number, true, null], [pr.number, false, "Fix it"]]);
  turns.showMade([madeOf("Another repository's", "https://github.com/acme/web/pull/1")]);
  assert.deepEqual(cardsOf(turns), [[pr.number, true, null], [pr.number, false, null]]);
});

test("each pull request has its card under the last turn that worked on it", () => {
  const both = [madeOf("Two", "https://github.com/acme/api/pull/2"), madeOf("One", pr.url)];
  const first = [...edited("1"), news("Opened #1."), you("2"), started, secondPr({}, "Opened #2."), said("m2"), finished];
  const turns = turnsOf(...first);
  turns.showMade(both);
  assert.deepEqual(cardsOf(turns), [[pr.number, false, "One"], [2, false, "Two"]]);
  turns.showMade(both.toReversed());
  assert.deepEqual(cardsOf(turns), [[pr.number, false, "One"], [2, false, "Two"]]);
  const again = turnsOf(...first, you("3"), started, news("Pushed to #1."), said("m3"), finished);
  again.showMade(both);
  assert.deepEqual(cardsOf(again), [[pr.number, true, null], [2, false, "Two"], [pr.number, false, "One"]]);
  const merged = turnsOf(...first, { kind: "pr_changed", pr: { ...pr, state: "merged", status: "merged" }, note: "" });
  assert.deepEqual(merged.all.flatMap(({ pr }) => (pr ? [pr.status] : [])), ["merged", pr.status]);
});

test("news of a pull request goes to the turn that has it, and leaves the others alone", () => {
  const both = [madeOf("Two", "https://github.com/acme/api/pull/2"), madeOf("One", pr.url)];
  const merged = [...edited("1"), news("Opened #1."), you("2"), started, secondPr({}, "Opened #2."), said("m2"), finished, secondPr({ state: "merged", status: "merged" }, "#2 was merged.")];
  const turns = turnsOf(...merged, news("maria commented on #1."));
  turns.showMade(both);
  assert.deepEqual(cardsOf(turns), [[pr.number, false, "One"], [2, false, "Two"]]);
});

test("a silent change of one pull request reaches its turn while another runs", () => {
  const silent = (change: object): EventKind => ({ kind: "pr_changed", pr: { ...pr, ...change }, note: "" });
  const turns = turnsOf(...edited("1"), news("Opened #1."), you("2"), started, secondPr({}, "Opened #2."), silent({ state: "merged", status: "merged" }));
  assert.deepEqual(turns.all.flatMap(({ pr }) => (pr ? [[pr.number, pr.status]] : [])), [[pr.number, "merged"], [2, pr.status]]);
});

test("a line of an earlier turn stays as it was once another has the pull request", () => {
  const changes = (status: PrStatus): EventKind => ({ kind: "pr_changed", pr: { ...pr, status }, note: "" });
  const turns = turnsOf(...edited("1"), changes("draft"), you("2"), started, changes("checks_fail"));
  assert.deepEqual(turns.all.map((turn) => [turn.pr?.status, turn.passedPrOn]), [["draft", true], ["checks_fail", false]]);
});

test("a turn with nothing for you leaves the card where you can see it", () => {
  const turns = turnsOf(...edited("1"), news("Opened #1."), news("The check passed."), started, { kind: "pr_changed", pr: { ...pr, status: "ready" }, note: "" }, said("m2"), hadNothing);
  turns.showMade([madeOf("Fix it", pr.url)]);
  const shown = turns.all.filter((turn) => turn.card && !turn.quiet);
  assert.deepEqual(shown.map((turn) => [turn.files.size, turn.pr?.status]), [[1, "ready"]]);
});

test("a pull request keeps its card when its repository is renamed", () => {
  const its = { ...pr, node: "PR_1", url: "https://github.com/acme/api/pull/1" };
  const renamed = { ...its, url: "https://github.com/acme/backend/pull/1" };
  const changed = (pr: PullRequest, note = ""): EventKind => ({ kind: "pr_changed", pr, note });
  const turns = turnsOf(...edited("1"), changed(its, "Checks failed."), ...edited("2"));
  turns.showMade([madeOf("Fix it", "PR_1", renamed.url)]);
  assert.deepEqual(cardsOf(turns).at(-1), [pr.number, false, "Fix it"]);
  const after = turnsOf(...edited("1"), changed(its, "Checks failed."), changed({ ...renamed, status: "ready" }), ...edited("2"));
  assert.deepEqual(cardsOf(after), [[pr.number, true, null], [pr.number, false, null]]);
  assert.equal(after.all.flatMap((turn) => turn.items).some((item) => item.is === "pr" && item.canAct), false);
});

test("one at another site with the same name has its own turn, card and news", () => {
  const its = { ...pr, node: "PR_1", url: "https://github.com/acme/api/pull/1" };
  const elsewhere = { ...its, url: "https://git.acme.dev/acme/api/pull/1", status: "ready" as const };
  const changed = (pr: PullRequest, note = ""): EventKind => ({ kind: "pr_changed", pr, note });
  const turns = turnsOf(you("1"), started, changed(its, "Checks failed."), said("m1"), finished, you("2"), started, changed(elsewhere), said("m2"), finished);
  turns.showMade([madeOf("There", "https://git.acme.dev/#PR_1"), madeOf("Here", "PR_1")]);
  assert.deepEqual(turns.all.map((turn) => [turn.pr?.url, turn.card?.title]), [[its.url, "Here"], [elsewhere.url, "There"]]);
  const canAct = (pr: PullRequest) => turnsOf(...edited("1"), changed(its, "Checks failed."), changed(pr)).all.flatMap((turn) => turn.items).some((item) => item.is === "pr" && item.canAct);
  assert.deepEqual([canAct(elsewhere), canAct({ ...its, status: "ready" })], [true, false]);
});

test("a change that isn't news updates the pull request and adds no line", () => {
  const edit = step("1", "edit", "a", { files: [{ path: "a", added: 2, removed: 1 }] });
  const before = [you("a"), started, edit, said("m"), finished, news("Checks failed.")];
  const silent = (change: object): EventKind => ({ kind: "pr_changed", pr: { ...pr, ...change }, note: "" });
  const canAct = (turns: Turns) => turns.all.flatMap((turn) => turn.items).map((item) => item.is === "pr" && item.canAct).at(-1);
  const again = turnsOf(...before, silent({ checks: "pending", status: "checks_run" }));
  assert.equal(again.all[0]!.pr?.checks, "pending");
  assert.equal(again.all.length, turnsOf(...before).all.length);
  assert.deepEqual([canAct(turnsOf(...before)), canAct(again)], [true, false]);
  assert.equal(canAct(turnsOf(...before, silent({ status: "changes_requested" }))), true);
});

test("news of one pull request leaves what another needs", () => {
  const edit = step("1", "edit", "a", { files: [{ path: "a", added: 2, removed: 1 }] });
  const second = (change: object, note = ""): EventKind => ({ kind: "pr_changed", pr: { ...pr, number: 2, url: "https://github.com/acme/api/pull/2", ...change }, note });
  const before = [you("a"), started, edit, said("m"), finished, news("Checks failed on #1.")];
  const canAct = (...events: EventKind[]) => turnsOf(...before, ...events).all.flatMap((turn) => turn.items).flatMap((item) => (item.is === "pr" && item.canAct ? [item.pr.number] : []));
  assert.deepEqual(canAct(second({ status: "checks_run" })), [1]);
  assert.deepEqual(canAct(second({ status: "ready" }, "The check passed on #2.")), [1, 2]);
  assert.deepEqual(canAct(second({}, "Checks failed on #2.")), [1, 2]);
  assert.deepEqual(canAct(second({}, "Checks failed on #2."), started), []);
  const shownAfter = (...events: EventKind[]) => turnsOf(...before, ...events).all[0]!.pr?.number;
  assert.equal(shownAfter(second({ status: "checks_run" })), 1);
  assert.equal(shownAfter(second({ state: "merged" }, "#2 was merged.")), 1);
  assert.equal(shownAfter({ ...news("#1 was merged."), pr: { ...pr, state: "merged" } } as EventKind, second({}, "Opened pull request #2.")), 2);
  assert.equal(turnsOf(...before, second({ state: "merged" }, "#2 was merged."), started, edit, finished).last!.pr?.number, 1);
});

test("a quiet turn keeps its lead and what it said, and isn't news", () => {
  const over: EventKind = { kind: "wait_over", id: "w", end: "happened", note: "The checks passed." };
  const ends = (...kinds: EventKind[]) => {
    const turns = turnsOf(over, started, step("1", "read", "a"), ...kinds);
    return [turns.last!.quiet, is(shown(turns.last!)), is(work(turns.last!)), turns.news];
  };
  assert.deepEqual(ends(hadNothing), [true, ["waited"], ["steps"], 0]);
  assert.deepEqual(ends(said("m", "Checks passed; waiting on review."), hadNothing), [true, ["waited", "said"], ["steps"], 0]);
  assert.deepEqual(ends(said("m", "It's merged."), finished), [false, ["waited", "said"], ["steps"], 1]);
  assert.deepEqual(ends(failed), [false, ["waited", "failed"], ["steps"], 0]);
});

test("making room, or a note while it works, is part of the work", () => {
  const turn = turnsOf(you("a"), started, { kind: "compacted" }, note("Setup finished."), said("m"), finished).last!;
  assert.deepEqual([is(shown(turn)), is(work(turn))], [["message", "note", "said"], ["note"]]);
});

test("a quiet turn only shows a work fold when it has work, and hides silent timers", () => {
  const timer = (id: string): EventKind => ({ kind: "waiting", id, for: { what: "time" }, text: "60 minutes", until_ms: 0 });
  const over = (id: string): EventKind => ({ kind: "wait_over", id, end: "happened", note: "60 minutes passed." });
  const subthread: EventKind = { kind: "subthread_finished", thread: "c1", title: "Design review", summary: "Looks good.", end: "finished" };
  const before = [you("a"), started, timer("w"), said("m"), finished];
  const last = (...kinds: EventKind[]) => turnsOf(...before, ...kinds).last!;
  const folds = (turn: Turn) => stretches(turn).some(({ work }) => work.size > 0);

  const timerNoop = last(over("w"), started, hadNothing);
  assert.deepEqual([is(lead(timerNoop)), folds(timerNoop)], [[], false]);

  const skipped = { kind: "skipped", last: 8, steps: 1, failed: 0 } as const;
  const timerSkipped = last(over("w"), started, skipped, hadNothing);
  assert.deepEqual([is(lead(timerSkipped)), folds(timerSkipped)], [["waited"], true]);

  const timerWorked = last(over("w"), started, step("1", "read", "a"), said("n", "Still waiting."), hadNothing);
  assert.deepEqual([is(lead(timerWorked)), folds(timerWorked)], [["waited"], true]);

  const prNoop = last(news("Checks passed."), started, hadNothing);
  assert.deepEqual([is(lead(prNoop)), folds(prNoop)], [["pr"], false]);

  const subNoop = last(subthread, started, hadNothing);
  assert.deepEqual([is(lead(subNoop)), folds(subNoop)], [["subthreads"], false]);

  const subNoteOnly = last(subthread, started, said("n", "Found a bug in login."), hadNothing);
  assert.deepEqual([is(shown(subNoteOnly)), folds(subNoteOnly)], [["subthreads", "said"], false]);

  const timerNoteOnly = last(over("w"), started, said("n", "Still waiting."), hadNothing);
  assert.deepEqual([is(shown(timerNoteOnly)), folds(timerNoteOnly)], [["waited", "said"], false]);

  const subWorked = last(subthread, started, step("1", "read", "a"), said("n", "Started next slice."), hadNothing);
  assert.deepEqual([is(lead(subWorked)), folds(subWorked)], [["subthreads"], true]);
});

test("a quiet turn shows changed files when it edited code, and passes PR status back when it didn't", () => {
  const edit = step("1", "edit", "a.ts", { files: [{ path: "a.ts", added: 3, removed: 1 }] });
  const opened: EventKind = { kind: "pr_changed", pr: { ...pr, status: "checks_run" }, note: "Opened #1." };
  const ready: EventKind = { kind: "pr_changed", pr: { ...pr, status: "ready" }, note: "Checks passed." };
  const checkOnly = turnsOf(you("a"), started, edit, opened, said("m"), finished, ready, started, step("2", "run", "gh pr checks"), hadNothing);
  assert.deepEqual(made(checkOnly.last!), []);
  assert.equal(checkOnly.all[0]!.pr?.status, "ready");

  const fixed = turnsOf(you("a"), started, edit, opened, said("m"), finished, news("Checks failed."), started, step("2", "edit", "b.ts", { files: [{ path: "b.ts", added: 2, removed: 0 }] }), hadNothing);
  assert.ok(made(fixed.last!).some((line) => line.opens === "changes"));
});

test("news that nobody started on isn't left ahead of the next turn", () => {
  const { all } = turnsOf(news("a"), you("b"), started, said("m"), finished);
  assert.deepEqual(all.map((turn) => is(turn.items)), [["pr"], ["message", "said"]]);
  assert.equal(all[0]!.state, "done");
});

test("unfinished Markdown only appears as a direct answer once a block can be shown", () => {
  const turns = turnsOf(started, said("start"), you("steer"));
  const visible = () => shown(turns.last!).map(({ key }) => key);
  const append = (append: string) => turns.hear({ live: "text", message: "live", append }, 5 * MINUTE);
  append("~~~ts\nconst one = 1;\n\n");
  append("const two = 2;\n~~~\n\n");
  assert.deepEqual(visible(), ["start", "steer"]);
  append("Next");
  assert.deepEqual(visible(), ["start", "steer", "live"]);
  turns.apply({ seq: 6, at_ms: 6 * MINUTE, ...said("live", "Done.") });
  assert.deepEqual(visible(), ["start", "steer", "live"]);
});

test("text on its way becomes its message in place, and the log has the last word", () => {
  const turns = turnsOf(you("a"), started);
  turns.hear({ live: "text", message: "m", append: "Hel" }, 0);
  turns.hear({ live: "text", message: "m", append: "lo" }, 0);
  const live = turns.last!.items.at(-1) as ItemOf<"said">;
  assert.deepEqual([live.live, live.content[0]!.block], [true, { type: "text", text: "Hello" }]);
  turns.apply({ seq: 9, at_ms: 0, ...said("m", "Hello!") });
  assert.equal(turns.last!.items.at(-1), live);
  assert.deepEqual([live.live, live.content[0]!.ref.seq], [false, 9]);
  turns.hear({ live: "text", message: "m", append: "again" }, 0);
  assert.deepEqual(live.content[0]!.block, { type: "text", text: "Hello!" });
});

test("text that was cut off is gone when its turn is over", () => {
  const turns = turnsOf(you("a"), started, said("m"));
  turns.hear({ live: "text", message: "n", append: "I was go" }, 0);
  turns.apply({ seq: 9, at_ms: 0, ...interrupted });
  assert.deepEqual(is(turns.last!.items), ["message", "said", "stopped"]);
  assert.equal(turns.last!.answer?.key, "m");
});

test("an event changes its own turn and nothing in the others", () => {
  const turns = turnsOf(you("a"), started, said("m"), finished, you("b"), started, step("1", "read", "a"), said("n"), step("2", "run", "b", { status: "running" }));
  turns.changes();
  const before = new Map(turns.last!.items.map((item) => [item.key, item.rev]));
  turns.apply({ seq: 10, at_ms: 5, ...step("2", "run", "b") });
  assert.deepEqual([...turns.changes()], [turns.last]);
  assert.deepEqual(turns.last!.items.filter((item) => before.get(item.key) !== item.rev).map((item) => item.key), ["9"]);
});

test("the same event costs the same in a long thread", () => {
  const long = new Turns();
  let seq = 0;
  const tell = (kind: EventKind) => long.apply({ seq: ++seq, at_ms: seq, ...kind });
  for (let i = 0; i < 2000; i++) for (const kind of [you(`u${i}`), started, step(`s${i}`, "read", "a"), said(`m${i}`), finished]) tell(kind);
  long.changes();
  let looked = 0;
  const all = new Proxy(long.all, { get: (list, key, self) => (typeof key === "string" && /^\d+$/.test(key) && looked++, Reflect.get(list, key, self)) });
  Object.defineProperty(long, "all", { value: all });
  for (const kind of [you("u"), started, step("s", "read", "a"), said("m"), finished]) tell(kind);
  assert.ok(looked < 60, `${looked}`);
  assert.equal(long.changes().size, 1);
});

test("a kind this version doesn't know is skipped", () => {
  assert.deepEqual(items({ kind: "teleported" } as unknown as EventKind), []);
});

test("news is what you can miss while you read back: not steps, not a question, and what the agent says only once it's the answer", () => {
  const going: EventKind[] = [you("a"), started, step("1", "read", "a"), said("m"), step("2", "read", "b"), said("n"), asked];
  assert.equal(turnsOf(...going).news, 1);
  assert.equal(turnsOf(...going, finished).news, 2);
  assert.equal(turnsOf(you("a"), started, replied("r"), finished).news, 2);
  assert.equal(turnsOf(you("a"), started, replied("r"), said("m"), finished).news, 3);
});

test("what was found is somewhere in the conversation, also when it's folded or gone", () => {
  const told = [you("a"), started, said("m", "Looking."), step("1", "read", "a"), step("2", "run", "b"), asked, answer, said("n", "Done."), finished, news(""), started, step("1", "run", "c"), finished];
  const turns = turnsOf(...told);
  const spot = (seq: number) => {
    const { turn, item, step } = turns.spot({ seq, at_ms: 0, ...told[seq - 1]! })!;
    return [turns.all.indexOf(turn), item?.key ?? null, step];
  };
  assert.deepEqual(spot(1), [0, "a", null]);
  assert.deepEqual(spot(3), [0, "m", null]);
  assert.deepEqual(spot(5), [0, "4", "2"], "a step is in the group that began before it");
  assert.deepEqual(spot(6), [0, "answer q", null], "a question is shown with its answer");
  assert.deepEqual(spot(7), [0, "answer q", null]);
  assert.deepEqual(spot(10), [0, null, null], "nothing shows it, so it's the turn before");
  assert.deepEqual(spot(12), [1, "12", "1"], "another turn's step can have the same ID");
});

const used = (id: string, title: string, base64: string): EventKind => ({ kind: "screen_used", by: "toy", id, title, content: [{ type: "image", mime: "image/jpeg", data: { base64 } }] });

test("a screen has one place in a turn, with the latest picture, and is live only where it was used last", () => {
  const turns = turnsOf(you("m1"), started, used("a", "To-dos", "one"), used("b", "Docs", "two"), finished, used("a", "2 to-dos", "three"), you("m2"), started, used("a", "Again", "four"), finished);
  const screens = () => turns.all.map(({ items }) => items.flatMap((item) => {
    if (item.is !== "screen" || item.picture?.block.type !== "image") return [];
    return [[item.title, item.picture.block.data, item.isOpen]];
  }));
  const [one, two, four] = [{ base64: "three" }, { base64: "two" }, { base64: "four" }];
  assert.deepEqual(screens(), [[["2 to-dos", one, false], ["Docs", two, false]], [["Again", four, false]]]);
  turns.showScreens([{ by: "toy", id: "a" }, { by: "toy", id: "b" }]);
  assert.deepEqual(screens(), [[["2 to-dos", one, false], ["Docs", two, true]], [["Again", four, true]]]);
  turns.apply({ seq: 99, at_ms: 1, ...you("m3") });
  turns.apply({ seq: 100, at_ms: 1, ...used("a", "Later", "five") });
  assert.deepEqual(screens().map((all) => all.map(([, , isOpen]) => isOpen)), [[false, true], [false], [true]]);
});

test("a closed screen whose picture came after the answer is still above it", () => {
  const turn = turnsOf(you("a"), started, said("m", "Looking."), step("1", "read", "a"), said("n"), used("page", "To-dos", "one"), finished).last!;
  assert.deepEqual(stretches(turn).map(({ items }) => is(items)), [["said"], ["steps", "screen", "said"]]);
});

test("a screen is with the work once it's closed", () => {
  const turns = turnsOf(you("a"), started, used("page", "To-dos", "one"), said("m"), finished);
  const places = () => [is(shown(turns.last!)), is(work(turns.last!))];
  const folded = [["message", "said"], ["screen"]];
  assert.deepEqual(places(), folded);
  turns.showScreens([{ by: "toy", id: "page" }]);
  assert.deepEqual(places(), [["message", "said", "screen"], []]);
  turns.showScreens([]);
  assert.deepEqual(places(), folded);
});

test("an agent in the background goes on after the turn, and only its latest steps are kept at hand", () => {
  const begun = [you("m1"), started, behind("a", "b"), ...["a1", "a2", "a3", "a4"].flatMap((id) => [its(id, "a"), its(id, "a", "done")]), its("a5", "a"), its("b1", "b"), its("c1", "c"), finished];
  const how = (turns: Turns, helper: string) => turns.latestOf(helper).map(({ id, status, cutOff = false }) => `${id} ${cutOff ? "cut off" : status}`);
  const turns = turnsOf(...begun);
  assert.deepEqual(how(turns, "a"), ["a2 done", "a3 done", "a4 done", "a5 running"]);
  assert.deepEqual([how(turns, "b"), how(turns, "c"), how(turns, "d")], [["b1 running"], ["c1 cut off"], []]);
  const later = turnsOf(...begun, behind("a"));
  assert.deepEqual([how(later, "a").at(-1), how(later, "b")], ["a5 running", ["b1 cut off"]]);
});

const its = (id: string, helper: string | null, status: "running" | "done" = "running", more: Partial<Extract<EventKind, { kind: "step" }>> = {}): EventKind => ({ kind: "step", id, action: "edit", subject: id, status, ...(helper !== null && { helper }), ...more });
const behind = (...helpers: string[]): EventKind => ({ kind: "background", tasks: helpers.map((helper) => ({ id: `task ${helper}`, subject: helper, helper })) });
const stepsIn = (turns: Turns) => turns.all.map((turn) => turn.items.flatMap((item) => (item.is === "steps" ? item.steps : [])).map(({ id, status, cutOff = false }) => `${id} ${cutOff ? "cut off" : status}`));

test("a step of an agent in the background ends in the turn it began in, however many came since", () => {
  const files = [{ path: "a.ts", added: 3, removed: 0 }];
  const turns = turnsOf(you("a"), started, behind("h"), its("1", "h"), finished, you("b"), started);
  assert.deepEqual(turns.latestOf("h").map(({ id }) => id), ["1"]);
  turns.changes();
  turns.apply({ seq: 8, at_ms: 8 * MINUTE, ...its("1", "h", "done", { files }) });
  assert.deepEqual(stepsIn(turns), [["1 done"], []]);
  assert.deepEqual([...turns.changes()], [turns.all[0]]);
  assert.deepEqual(turns.latestOf("h").map(({ id, took }) => [id, took]), [["1", 5 * MINUTE]]);
  assert.deepEqual(turns.all.map((turn) => [...turn.files.keys()]), [["a.ts"], []]);
  turns.apply({ seq: 9, at_ms: 9 * MINUTE, ...its("2", "h") });
  assert.deepEqual(stepsIn(turns), [["1 done"], ["2 running"]], "what it does next is in the turn it's in");
});

test("what a step from an earlier turn shows is news, so it's in the turn that's going on", () => {
  const turns = turnsOf(you("a"), started, behind("h"), its("1", "h"), finished, you("b"), started, its("1", "h", "done", { result: [file] }));
  assert.deepEqual(turns.all.map((turn) => is(turn.items)), [["message", "steps"], ["message", "card"]]);
});

test("a step that ends after its turn was cut short did finish", () => {
  assert.deepEqual(stepsIn(turnsOf(you("a"), started, its("1", null), interrupted, you("b"), started, its("1", null, "done"))), [["1 done"], []]);
  assert.deepEqual(stepsIn(turnsOf(you("a"), started, its("1", null), interrupted, you("b"), started, its("1", null))), [["1 cut off"], ["1 running"]], "one that begins is another, with the same ID");
});

test("a step that comes before its turn starts isn't cut off", () => {
  assert.deepEqual(stepsIn(turnsOf(you("a"), its("1", null))), [["1 running"]]);
  assert.deepEqual(stepsIn(turnsOf(you("a"), its("1", null), started)), [["1 running"]]);
});

test("a step of the agent isn't one of an agent in the background that has the same ID", () => {
  const turns = turnsOf(you("a"), started, behind("h"), its("1", "h"), finished, you("b"), started, its("1", null));
  assert.deepEqual(stepsIn(turns), [["1 running"], ["1 running"]]);
  assert.deepEqual(turns.latestOf("h").map(({ helper }) => helper), ["h"]);
});

test("an agent still runs in the background when that's only known after its turn, and none does in the archive", () => {
  const late = [you("a"), started, its("1", "h"), finished];
  assert.deepEqual(stepsIn(turnsOf(...late)), [["1 cut off"]]);
  assert.deepEqual(stepsIn(turnsOf(...late, behind("h"))), [["1 running"]]);
  assert.deepEqual(stepsIn(turnsOf(...late, behind("h"), { kind: "archived", why: "merged" }))[0], ["1 cut off"]);
});

test("steps and pictures that come between two turns don't draw the next one's in", () => {
  const seen = { result: [image] };
  const turns = turnsOf(you("a"), started, finished, its("1", null, "done", seen), started, its("2", null, "done", seen));
  assert.deepEqual(turns.all.map((turn) => is(turn.items)), [["message", "steps"], ["steps"]]);
});

test("a line about a wait stays in its turn once that's over, whatever results come later", () => {
  assert.deepEqual(turnsOf(you("a"), started, waitFor("s"), finished, waitOver, started, finished, end("s")).all.map((turn) => is(turn.items)), [["message"], ["waited"], ["subthreads"]]);
});

test("adopting a thread shows in both, outside of the work", () => {
  const adopted: EventKind = { kind: "subthread_adopted", thread: "s", title: "S" };
  const turn = turnsOf(you("a"), started, adopted, said("m"), finished).last!;
  assert.equal(only(shown(turn), "contact").did, "adopted");
  const by = { thread: "p", title: "P" };
  const notes = (...events: EventKind[]) => turnsOf(you("a"), started, said("m"), finished, ...events).last!.items.flatMap((item) => (item.is === "note" ? [[item.text, item.by]] : []));
  assert.deepEqual(notes({ kind: "parent_changed", parent: by }), [["Adopted by", by]]);
  assert.deepEqual(notes({ kind: "parent_changed" }), [["Made top-level.", undefined]]);
});

const permissionNote = (text = "Claude needs your permission.", end?: PermissionEnd): EventKind => ({ kind: "note", text, permission: { id: "p", ...(end && { end }) } });
const permissionRow = (change: Partial<PermissionRow> = {}): PermissionRow => ({
  id: "p", stage: "waiting", title: "Add Toy?", says: "Claude needs your permission", trouble: null, whereToAnswer: null, canReview: true, canDecline: true, targetArtifact: null, ...change,
});

test("a permission request is where its note is until its outcome's note takes over", () => {
  const events = [you("Add it"), started, said("a", "Found it."), permissionNote(), said("b", "I'll wait.")];
  const turns = reduced(log(...events));
  const all = () => turns.all.flatMap(shown);
  const request = () => all().find((item) => item.is === "permission");
  assert.deepEqual(is(all()), ["message", "said", "permission", "said"]);
  assert.equal(request()?.row, null, "only the note's words are left");
  for (const stage of ["waiting", "approved", "done"] as const) {
    turns.showPermissions([permissionRow({ stage })]);
    assert.equal(request()?.row?.stage, stage);
    assert.deepEqual(turns.permissionsWithoutNote, []);
  }
  for (const event of log(...events, permissionNote("You added Toy", "done")).slice(-1)) turns.apply(event);
  assert.deepEqual(is(all()), ["message", "said", "said", "note"], "it's said once, also while the request is there");
  turns.showPermissions([]);
  assert.deepEqual(is(all()), ["message", "said", "said", "note"]);
});

test("an outcome's note says how a permission request ended, also without the request's or after a newer one", () => {
  for (const [end, mark] of [["done", "done"], ["declined", "close"], ["over", undefined], ["unknown", undefined]] as const) {
    const turns = reduced(log(you("Add it"), started, permissionNote("It ended", end)));
    turns.showPermissions([permissionRow({ stage: "done" })]);
    const items = turns.all.flatMap(shown);
    assert.deepEqual(is(items), ["message", "note"], end);
    assert.equal((items[1] as ItemOf<"note">).mark, mark, end);
    assert.deepEqual(turns.permissionsWithoutNote, [], end);
  }
  const newer: EventKind = { kind: "note", text: "Claude needs your permission.", permission: { id: "q" } };
  const turns = reduced(log(you("Add it"), started, permissionNote(), newer, permissionNote("It took that back", "over")));
  turns.showPermissions([permissionRow({ id: "q" })]);
  const items = turns.all.flatMap(shown);
  assert.deepEqual(is(items), ["message", "permission", "note"]);
  assert.equal((items[1] as ItemOf<"permission">).row?.id, "q");
});

test("a permission's outcome stays in sight as its agent goes on", () => {
  const turns = reduced(log(you("Add it"), started, permissionNote(), said("a", "I'll wait."), finished, permissionNote("You added Toy", "done"), started, said("b", "It works.")));
  const all = turns.all.flatMap((turn) => stretches(turn));
  const outcome = turns.all.flatMap(({ items }) => items).find((item) => item.is === "note");
  assert.ok(outcome);
  assert.ok(!all.some(({ work }) => work.has(outcome)), "it isn't folded with the work");
});

test("a permission request without a note comes at the end", () => {
  const turns = reduced(log(you("Add it"), started));
  const [first, second] = [permissionRow({ id: "x" }), permissionRow({ id: "y", stage: "approved" })];
  turns.showPermissions([first, second]);
  assert.deepEqual(turns.permissionsWithoutNote, [first, second]);
  turns.showPermissions([]);
  assert.deepEqual(turns.permissionsWithoutNote, []);
});

test("resource links in step results stay inside the step while shown links still stand alone", () => {
  const spill: Block = {
    type: "resource_link",
    uri: "file:///home/you/.meh/accounts/antigravity/.gemini/antigravity-cli/brain/s1/.system_generated/steps/1/output.txt",
    name: "mcp_tool_output",
    mime: "text/plain",
    bytes: 4096,
  };
  const turn = turnsOf(
    you("a"),
    started,
    step("1", "other", "Sentry.search_traces", { result: [spill] }),
    step("2", "other", "bench.run", { result: [spill, { type: "text", text: "ok" }, image, file] }),
    { kind: "shown", content: [spill], by: "show" },
    said("m", "Done."),
    finished,
  ).last!;
  const cards = shown(turn).filter((item): item is ItemOf<"card"> => item.is === "card");
  assert.equal(cards.length, 2);
  assert.deepEqual(cards.map(({ placed }) => [placed.block.type, placed.ref]), [
    ["resource", { seq: 4, index: 3 }],
    ["resource_link", { seq: 5, index: 0 }],
  ]);
  assert.deepEqual(seenIn(turn), [[{ seq: 4, index: 2 }]]);
});

test("tool widgets form a surfaced shelf outside folded work and above the agent reply", () => {
  const widget = (title: string) => ({ title, blocks: [{ block: "quiet" as const, text: "ok" }] });
  const events = log(
    you("a"),
    started,
    step("s1", "other", "sentry_get_issue_details"),
    step("s2", "other", "sentry_get_issue_details"),
    step("s3", "other", "sentry_get_issue_details"),
    said("m", "Here are the issues."),
    finished,
  );
  const turns = new Turns();
  turns.showWidgets({
    3: widget("MEH-S · couldn't delete worktree"),
    4: widget("MEH-V · couldn't tell when worktree was used"),
    5: widget("MEH-S · couldn't delete worktree"),
  });
  for (const event of events) turns.apply(event);
  const turn = turns.last!;
  assert.deepEqual(is(shown(turn)), ["message", "widgets", "said"]);
  assert.deepEqual(is(work(turn)), ["steps"]);
  const shelf = only(shown(turn), "widgets");
  assert.deepEqual(shelf.entries.map(({ seq, widget: w }) => [seq, w.title]), [
    [4, "MEH-V · couldn't tell when worktree was used"],
    [5, "MEH-S · couldn't delete worktree"],
  ]);

  const skippedTurn = new Turns();
  for (const event of [
    events[0]!,
    events[1]!,
    { seq: 3, at_ms: 3 * MINUTE, kind: "skipped" as const, last: 5, steps: 3, failed: 0 },
    events[5]!,
    events[6]!,
  ]) skippedTurn.apply(event);
  assert.equal(skippedTurn.applyWidget(3, widget("MEH-S · couldn't delete worktree")), true);
  assert.equal(skippedTurn.applyWidget(4, widget("MEH-V · couldn't tell when worktree was used")), true);
  assert.deepEqual(is(shown(skippedTurn.last!)), ["message", "widgets", "said"]);
  assert.equal(only(shown(skippedTurn.last!), "widgets").key, "widgets turn 1");
  assert.deepEqual(
    only(shown(skippedTurn.last!), "widgets").entries.map(({ seq }) => seq),
    [3, 4],
  );

  const zeroStepSkipped = new Turns();
  for (const event of [
    events[0]!,
    events[1]!,
    { seq: 3, at_ms: 3 * MINUTE, kind: "skipped" as const, last: 5, steps: 0, failed: 0 },
    events[5]!,
    events[6]!,
  ]) zeroStepSkipped.apply(event);
  assert.equal(zeroStepSkipped.applyWidget(4, widget("MEH-ZERO")), true);
  assert.deepEqual(
    only(shown(zeroStepSkipped.last!), "widgets").entries.map((e) => e.widget.title),
    ["MEH-ZERO"],
  );

  const crossNoteLive = new Turns();
  const crossEvents = log(
    you("a"),
    started,
    { kind: "step", id: "s1", action: "other", subject: "sentry", status: "running" },
    note("Midway."),
    { kind: "step", id: "s1", action: "other", subject: "sentry", status: "done" },
    said("m", "Done."),
    finished,
  );
  for (const event of crossEvents) crossNoteLive.apply(event);
  assert.equal(crossNoteLive.applyWidget(5, widget("MEH-LATE")), true);
  const crossNoteReplay = new Turns();
  crossNoteReplay.showWidgets({ 5: widget("MEH-LATE") });
  for (const event of crossEvents) crossNoteReplay.apply(event);
  assert.deepEqual(
    stretches(crossNoteLive.last!).map((s) =>
      s.items.filter((i): i is ItemOf<"widgets"> => i.is === "widgets").map((w) => [w.key, w.entries.map((e) => e.seq)]),
    ),
    stretches(crossNoteReplay.last!).map((s) =>
      s.items.filter((i): i is ItemOf<"widgets"> => i.is === "widgets").map((w) => [w.key, w.entries.map((e) => e.seq)]),
    ),
  );

  const outOfOrder = new Turns();
  for (const event of events) outOfOrder.apply(event);
  outOfOrder.applyWidget(4, widget("MEH-4"));
  outOfOrder.applyWidget(5, widget("MEH-5"));
  const keyBefore = only(shown(outOfOrder.last!), "widgets").key;
  outOfOrder.applyWidget(3, widget("MEH-3"));
  const keyAfter = only(shown(outOfOrder.last!), "widgets").key;
  assert.equal(keyAfter, keyBefore);

  const splitByNote = new Turns();
  splitByNote.showWidgets({ 3: widget("MEH-1"), 5: widget("MEH-2") });
  for (const event of log(
    you("a"),
    started,
    step("s1", "other", "sentry"),
    note("Paused midway."),
    step("s2", "other", "sentry"),
    said("m", "Done."),
    finished,
  )) splitByNote.apply(event);
  const splitShelves = stretches(splitByNote.last!).map((s) =>
    s.items.filter((item): item is ItemOf<"widgets"> => item.is === "widgets").map((w) => w.entries.map((e) => e.widget.title)),
  );
  assert.deepEqual(splitShelves, [[["MEH-1"]], [["MEH-2"]]]);

  const trailing = new Turns();
  trailing.showWidgets({ 3: widget("MEH-1"), 5: widget("MEH-2") });
  for (const event of log(
    you("a"),
    started,
    step("s1", "other", "sentry"),
    said("m", "Summary."),
    step("s2", "other", "sentry"),
    finished,
  )) trailing.apply(event);
  assert.deepEqual(is(shown(trailing.last!)), ["message", "widgets", "said"]);
  assert.deepEqual(
    only(shown(trailing.last!), "widgets").entries.map((e) => e.widget.title),
    ["MEH-1", "MEH-2"],
  );

  const liveInterrupted = new Turns();
  liveInterrupted.showWidgets({ 3: widget("MEH-1"), 4: widget("MEH-2") });
  const liveEvents = log(you("a"), started, step("s1", "other", "sentry"), step("s2", "other", "sentry"), interrupted);
  liveInterrupted.apply(liveEvents[0]!);
  liveInterrupted.apply(liveEvents[1]!);
  liveInterrupted.apply(liveEvents[2]!);
  liveInterrupted.hear({ live: "text", message: "draft", append: "Checking" }, 3 * MINUTE);
  liveInterrupted.apply(liveEvents[3]!);
  liveInterrupted.apply(liveEvents[4]!);
  const replayed = new Turns();
  replayed.showWidgets({ 3: widget("MEH-1"), 4: widget("MEH-2") });
  for (const event of liveEvents) replayed.apply(event);
  assert.deepEqual(
    stretches(liveInterrupted.last!).map((s) => s.items.filter((i) => i.is === "widgets").length),
    stretches(replayed.last!).map((s) => s.items.filter((i) => i.is === "widgets").length),
  );

  const quiet = new Turns();
  quiet.showWidgets({ 3: widget("MEH-1") });
  for (const event of log(you("a"), started, step("s1", "other", "sentry"), hadNothing)) quiet.apply(event);
  assert.deepEqual(is(shown(quiet.last!)), ["message"]);
  assert.ok(work(quiet.last!).some((item) => item.is === "widgets"));
});

test("widget tab labels use short prefixes, disambiguate duplicates, and handle untitled widgets", () => {
  const mk = (seq: number, title?: string) => ({ seq, widget: { ...(title !== undefined ? { title } : {}), blocks: [] } });
  assert.deepEqual(
    widgetTabLabels([
      mk(1, "MEH-S · couldn't delete what's left of worktrees"),
      mk(2, "MEH-V · couldn't tell when a worktree was used"),
      mk(3, "2 issues · is:unresolved"),
    ]),
    ["MEH-S", "MEH-V", "2 issues"],
  );
  assert.deepEqual(
    widgetTabLabels([
      mk(1, "2 issues · is:unresolved"),
      mk(2, "2 issues · level:error"),
    ]),
    ["2 issues · is:unresolved", "2 issues · level:error"],
  );
  assert.deepEqual(
    widgetTabLabels([mk(1, "Error"), mk(2, "Error")]),
    ["Error (1)", "Error (2)"],
  );
  assert.deepEqual(
    widgetTabLabels([mk(1), mk(2, "")]),
    ["Widget (1)", "Widget (2)"],
  );
});

test("a changed memory is a quiet line that doesn't start or end a turn", () => {
  const changed: EventKind = { kind: "memory_changed", content_hash: "abc" };
  const turns = turnsOf(you("a"), started, said("m", "Done."), finished, changed);
  assert.deepEqual(turns.all.map(({ state }) => state), ["done", "ahead"]);
  assert.equal(only(turns.all.flatMap(({ items }) => items), "note").text, "Memory updated");
});

test("agent work arriving without turn_started still folds under Worked for", () => {
  const subDone = (thread: string, title: string): EventKind => ({ kind: "subthread_finished", thread, title, summary: "Done.", end: "finished" });
  const readSub = (thread: string, title: string): EventKind => ({ kind: "thread_read", thread, title });
  const events: EventKind[] = [
    you("a"), started, said("m0", "Waiting."), finished,
    note("Background task finished."),
    step("s1", "run", "mise look see"),
    said("m1", "Exercising cmdk."),
    step("s2", "read", "cmdk.png"),
    said("m2", "Checked screenshots."),
    subDone("sub1", "Review (Astra)"),
    readSub("sub1", "Review (Astra)"),
    step("s3", "other", "Manage task"),
    said("m3", "Astra finished."),
  ];
  const turns = turnsOf(...events);
  assert.equal(turns.all.length, 2);
  const autonomous = turns.all[1]!;
  assert.equal(autonomous.begun, true);
  assert.deepEqual(is(lead(autonomous)), []);
  assert.deepEqual(clusters(autonomous), [
    [["note", "steps"], ["m1"], true],
    [["steps"], ["m2"], true],
    [["subthreads", "contact", "steps"], ["m3"], true],
  ]);

  const laterStarted = turnsOf(...events, started, step("s4", "read", "a.rs"), said("m4", "Fixed."), finished).all[1]!;
  assert.deepEqual(is(lead(laterStarted)), []);
  assert.deepEqual(clusters(laterStarted), [
    [["note", "steps"], ["m1"], true],
    [["steps"], ["m2"], true],
    [["subthreads", "contact", "steps"], ["m3"], true],
    [["steps"], ["m4"], true],
  ]);

  const withNext = turnsOf(...events, you("b"), started, said("m5", "On it."), finished);
  assert.equal(withNext.all.length, 3);
  assert.deepEqual(is(lead(withNext.all[2]!)), ["message"]);

  const trailingStep = turnsOf(you("a"), started, said("m0", "Waiting."), finished, subDone("sub0", "Early"), step("s1", "run", "ls")).all[1]!;
  assert.deepEqual(is(lead(trailingStep)), ["subthreads"]);
  assert.deepEqual(clusters(trailingStep), [[["steps"], [], true]]);

  const liveAhead = turnsOf(you("a"), started, said("m0", "Waiting."), finished, note("Woke up."));
  liveAhead.hear({ live: "text", message: "draft", append: "Streaming" }, 5 * MINUTE);
  assert.deepEqual(stretches(liveAhead.last!).map(({ settled, answer }) => [settled, answer]), [[false, null]]);

  const runningSlice = turnsOf(step("s1", "run", "cargo test", { status: "running" })).last!;
  assert.deepEqual(stretches(runningSlice).map(({ settled }) => settled), [false]);
});

test("artifact cards collapse per artifact within a turn and drop opened events", () => {
  const artifact = (id: string, name: string, mime: string): EventKind => ({
    kind: "shown",
    by: "artifact",
    content: [{ type: "resource_link", uri: `meh://artifact/${id}`, name, mime }],
  });
  const cardsOf = (turn: Turn, view: "transcript" | "summary" = "transcript") =>
    presentation(turn, view)
      .stretches.flatMap(({ items, work: folded }) => items.filter((item) => !folded.has(item)))
      .filter((item): item is ItemOf<"card"> => item.is === "card")
      .map(({ placed: { block } }) => (block.type === "resource_link" ? [block.uri, block.name, block.mime] : []));

  const turns = turnsOf(
    you("t1"),
    started,
    artifact("art1", "Wide-Event Store for Agents (Proposal v13)", "Created · Space Artifact · v1"),
    said("a1", "Drafted v1, polishing layout."),
    artifact("art1", "Wide-Event Store for Agents (Proposal v13)", "Updated · v2 · Upgrade to presentation-ready illustrated narrative"),
    artifact("art1", "Wide-Event Store for Agents (Proposal v13)", "Updated · v3 · Fix mobile grid overflow and polish Figure 1"),
    artifact("art1", "Wide-Event Store for Agents (Proposal v13)", "Opened · Space Artifact · v3"),
    said("a2", "Let me know if you want to adjust anything!"),
    finished,

    you("t2"),
    started,
    artifact("art1", "Wide-Event Store for Agents (Proposal v13)", "Updated · v4 · Add competitive matrix"),
    artifact("art1", "Wide-Event Store for Agents (Proposal v14)", "Updated · v5 · Tighten numbers · align $0.0111/M rounding"),
    artifact("art1", "Wide-Event Store for Agents (Proposal v14)", "Opened · Space Artifact · v5"),
    artifact("art2", "Rollout Checklist", "Created · Project Artifact · v1"),
    artifact("art2", "Rollout Checklist", "Updated · v2 · Add validation gate"),
    said("a3", "Updated the proposal and added a rollout checklist."),
    finished,

    you("t3"),
    started,
    artifact("art1", "Wide-Event Store for Agents (Proposal v14)", "Opened · Archived · Space Artifact · v5"),
    said("a4", "Opened it for you."),
    finished,
  );

  assert.equal(turns.all.length, 3);
  for (const view of ["transcript", "summary"] as const) {
    assert.deepEqual(cardsOf(turns.all[0]!, view), [
      ["meh://artifact/art1", "Wide-Event Store for Agents (Proposal v13)", "Created · Space Artifact · v3"],
    ]);
    assert.deepEqual(cardsOf(turns.all[1]!, view), [
      ["meh://artifact/art1", "Wide-Event Store for Agents (Proposal v14)", "Updated · v5 · Tighten numbers · align $0.0111/M rounding"],
      ["meh://artifact/art2", "Rollout Checklist", "Created · Project Artifact · v2"],
    ]);
    assert.deepEqual(cardsOf(turns.all[2]!, view), []);
  }

  const onlyOpened = turnsOf(artifact("art1", "Proposal", "Opened · Space Artifact · v1"));
  assert.equal(onlyOpened.all.length, 0);

  const steered = turnsOf(
    you("s1"),
    started,
    artifact("art1", "Proposal", "Created · Space Artifact · v1"),
    asked,
    answer,
    artifact("art1", "Proposal", "Updated · v2 · Add enterprise tier"),
    artifact("art1", "Proposal", "Updated · v3 · Add enterprise pricing table"),
    said("s2", "Added the enterprise pricing table."),
    finished,
  );
  assert.equal(steered.all.length, 1);
  assert.deepEqual(cardsOf(steered.all[0]!, "transcript"), [
    ["meh://artifact/art1", "Proposal", "Created · Space Artifact · v1"],
    ["meh://artifact/art1", "Proposal", "Updated · v3 · Add enterprise pricing table"],
  ]);
  assert.deepEqual(cardsOf(steered.all[0]!, "summary"), [
    ["meh://artifact/art1", "Proposal", "Created · Space Artifact · v1"],
    ["meh://artifact/art1", "Proposal", "Updated · v3 · Add enterprise pricing table"],
  ]);
});
