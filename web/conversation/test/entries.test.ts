import assert from "node:assert/strict";
import { test } from "node:test";
import type { Names } from "../src/bridge.ts";
import { type Entry, build } from "../src/entries.ts";
import type { Block, Event, EventKind, Step, Summary, Usage } from "../src/proto.ts";
import { type Part, answered, madeBy, modelChanged, needsFix, paused, pullRequest, stateLine, stepLine, stepsSentence, testResult } from "../src/words.ts";

const usage: Usage = { input: 0, output: 0, cache_read: 0, cache_write: 0 };
const started: EventKind = { kind: "turn_started" };
const finished: EventKind = { kind: "turn_finished", outcome: "finished", usage };
const note = (text: string): EventKind => ({ kind: "note", text });
const step = (id: string, action: Step["action"], subject: string, more: Partial<Step> = {}): EventKind => ({
  kind: "step", id, action, subject, status: "done", ...more,
});
const said = (id: string, text = "hi"): EventKind => ({ kind: "agent_message", id, content: [{ type: "text", text }] });
const asked: EventKind = { kind: "asked", id: "q", question: "Which?", choices: ["A", "B"], pick: 0 };
const image: Block = { type: "image", mime: "image/png", data: { base64: "" } };

const log = (...kinds: EventKind[]) => kinds.map((kind, i): Event => ({ seq: i + 1, at_ms: i * 60_000, ...kind }));
const entries = (...kinds: EventKind[]) => build(log(...kinds));
const kinds = (list: Entry[]) => list.map((entry) => entry.is);
const only = <K extends Entry["is"]>(list: Entry[], is: K) => {
  const found = list.filter((entry): entry is Extract<Entry, { is: K }> => entry.is === is);
  assert.equal(found.length, 1);
  return found[0]!;
};

const words = (parts: Part[]) =>
  parts.map((part) => {
    if (typeof part === "string") return part;
    if ("code" in part) return `\`${part.code}\``;
    if ("strong" in part) return `*${part.strong}*`;
    if ("added" in part) return `+${part.added}`;
    if ("removed" in part) return `−${part.removed}`;
    return part.said;
  }).join("");
const sentence = (...list: EventKind[]) => words(stepsSentence(only(entries(...list), "steps")));

const names: Names = {
  devices: { phone: "your phone" },
  profiles: { p: { agent: "Claude", name: "Work Claude" } },
  models: { "claude-sonnet-5-5": "Sonnet" },
};
const today = new Date(2026, 2, 4, 9, 0).getTime();
const at = (hours: number, minutes: number) => new Date(2026, 2, 4, hours, minutes).getTime();

test("steps in a row are one line, and anything shown between them splits it", () => {
  assert.deepEqual(kinds(entries(step("1", "read", "a"), step("2", "read", "b"))), ["steps"]);
  assert.deepEqual(kinds(entries(step("1", "read", "a"), said("m"), step("2", "read", "b"))), ["steps", "message", "steps"]);
  assert.deepEqual(kinds(entries(step("1", "read", "a"), { kind: "renamed", title: "x" }, step("2", "read", "b"))), ["steps"]);
});

test("a step's later event replaces it where it was", () => {
  const list = entries(step("1", "run", "ls", { status: "running" }), said("m"), step("1", "run", "ls"));
  assert.deepEqual(kinds(list), ["steps", "message"]);
  assert.equal(only(list, "steps").steps.length, 1);
  assert.equal(only(list, "steps").steps[0]!.status, "done");
});

test("the sentence says what the steps did, in the order they started", () => {
  assert.equal(
    sentence(
      step("1", "read", "src/auth/refresh.rs"),
      step("2", "search", "refresh_token"),
      step("3", "edit", "src/auth/refresh.rs", { files: [{ path: "src/auth/refresh.rs", added: 18, removed: 6 }] }),
    ),
    "Read 1 file, searched for `refresh_token`, edited `refresh.rs` +18 −6.",
  );
});

test("the same file read twice is one file, and edits to several add up", () => {
  const edit = (id: string, path: string) => step(id, "edit", path, { files: [{ path, added: 2, removed: 1 }] });
  assert.equal(
    sentence(step("1", "read", "a.rs"), step("2", "read", "a.rs"), edit("3", "a.rs"), edit("4", "b.rs"), edit("5", "a.rs")),
    "Read 1 file, edited 2 files +6 −3.",
  );
});

test("a command that is still going is in the present tense, until its turn ends", () => {
  const list: EventKind[] = [started, step("1", "read", "a"), step("2", "run", "cargo test", { status: "running" })];
  assert.equal(sentence(...list), "Read 1 file, running `cargo test`.");
  assert.equal(sentence(...list, finished), "Read 1 file, ran `cargo test`. 1 step didn't finish.");
  assert.equal(sentence(started, step("2", "run", "ls", { status: "running" }), finished), "Ran `ls`. It didn't finish.");
});

test("failures are said in words", () => {
  assert.equal(sentence(step("1", "run", "cargo build", { status: "failed" })), "Ran `cargo build`. It failed.");
  assert.equal(sentence(step("1", "read", "a"), step("2", "run", "b", { status: "failed" })), "Read 1 file, ran `b`. 1 step failed.");
});

test("a command's exit code is said as it is", () => {
  const missing = (id: string) => step(id, "run", "ls x", { status: "failed", result: [{ type: "text", text: "Exit code 2\nls: x: No such file" }] });
  assert.equal(sentence(missing("1")), "Ran `ls x`. It ended with exit code 2.");
  assert.equal(sentence(step("1", "read", "a"), missing("2")), "Read 1 file, ran `ls x`. 1 command ended with exit code 2.");
  assert.equal(sentence(missing("1"), missing("2"), step("3", "run", "b", { status: "failed" })), "Ran 3 commands. 2 commands ended with an exit code. 1 step failed.");
});

test("a long or many-line command is cut to fit the sentence", () => {
  assert.equal(sentence(step("1", "run", "cat <<E\nhello\nE")), "Ran `cat <<E…`.");
  assert.ok(sentence(step("1", "run", "x".repeat(500))).length < 100);
});

test("other tools are named, and a description isn't shown as code", () => {
  assert.equal(sentence(step("1", "other", "bench-tools.refresh")), "Used `bench-tools.refresh`.");
  assert.equal(sentence(step("1", "other", "Find refresh callers")), "Used “Find refresh callers”.");
  assert.equal(sentence(step("1", "other", "")), "Used a tool.");
});

test("a helper's steps are a line of their own, even mixed in with the agent's", () => {
  const list = entries(step("1", "read", "a", { helper: "Find callers" }), step("2", "read", "b"), step("3", "read", "c", { helper: "Find callers" }));
  assert.deepEqual(list.map((entry) => entry.is === "steps" && words(stepsSentence(entry))), [
    "A helper, Find callers, read 2 files.",
    "Read 1 file.",
  ]);
});

test("test results are read from what the runner printed", () => {
  assert.equal(testResult("test result: ok. 4 passed; 0 failed; 0 ignored\ntest result: ok. 3 passed; 0 failed"), "All 7 tests pass.");
  assert.equal(testResult("===== 1 failed, 5 passed in 0.31s ====="), "1 of 6 tests failed.");
  assert.equal(testResult("Tests:       12 passed, 12 total"), "All 12 tests pass.");
  assert.equal(testResult("      Tests  1 passed (1)"), "The test passes.");
  assert.equal(testResult("ℹ pass 9\nℹ fail 2"), "2 of 11 tests failed.");
  assert.equal(testResult("I think 4 passed and 2 failed"), null);
});

test("picking a model and then its effort is one switch", () => {
  const pick = (model: string, effort?: string) => ({ kind: "model_changed", choice: { model, effort } }) as const;
  const list = entries(pick("a"), pick("a", "high"), step("1", "read", "a"), pick("b"));
  assert.deepEqual(kinds(list), ["model", "steps", "model"]);
  assert.equal(only(entries(pick("a"), pick("a", "high")), "model").choice.effort, "high");
});

test("images, files and apps leave their step and say which one made them", () => {
  const list = entries(step("1", "run", "cargo bench", { result: [{ type: "text", text: "ok" }, image] }), step("2", "read", "a"));
  assert.deepEqual(kinds(list), ["steps", "card"]);
  const card = only(list, "card");
  assert.deepEqual(card.placed.ref, { seq: 1, index: 1 });
  assert.equal(words(madeBy(card.by)), "From `cargo bench`");
  const read = (path: string) => words(madeBy({ id: "3", action: "read", subject: path, status: "done" }));
  assert.equal(read("docs/a.png"), "From `docs/a.png`");
  assert.equal(read("/home/you/pictures/2026/show/a.png"), "From `…/show/a.png`");
});

test("a card points at the event that has its content now", () => {
  const list = entries(step("1", "run", "x", { status: "running" }), step("1", "run", "x", { result: [image] }));
  assert.deepEqual(only(list, "card").placed.ref, { seq: 2, index: 0 });
});

test("an answered question folds to what was chosen, where and when", () => {
  const answer: EventKind = { kind: "answered", id: "q", answer: "A", device: "phone" };
  const entry = { ...only(entries(asked, answer), "answered"), answer: { text: "A", device: "phone", at: at(13, 15) } };
  assert.equal(words(answered(entry, "Claude", names, today)), "Claude asked, “Which?” You chose *A*, from your phone, at 13:15.");
  const own = { ...entry, answer: { text: "Neither", device: "gone", at: at(13, 15) } };
  assert.equal(words(answered(own, "Claude", names, today)), "Claude asked, “Which?” You said *“Neither”* at 13:15.");
});

test("a question nobody can answer any more isn't left open", () => {
  const interrupted: EventKind = { kind: "turn_finished", outcome: "interrupted", usage };
  const last = (...events: EventKind[]) => entries(started, asked, ...events).find((entry) => entry.is === "answered");
  assert.equal(last(interrupted)?.answer, null);
  assert.equal(last(finished, { kind: "user_message", id: "m", content: [], device: "laptop" })?.answer, null);
  assert.equal(last(finished, { kind: "archived", why: "by_hand" })?.answer, null);
});

test("a question asked just before finishing stays open", () => {
  assert.equal(only(entries(started, asked), "question").id, "q");
  assert.equal(only(entries(started, asked, finished), "question").id, "q");
  const answer: EventKind = { kind: "answered", id: "q", answer: "A", device: "phone" };
  assert.equal(only(entries(started, asked, finished, answer, started), "answered").answer?.text, "A");
});

test("don't resume keeps the pause and the limit's name", () => {
  const pause: EventKind = { kind: "paused", window: "5-hour", until_ms: at(14, 30), auto_resume: true };
  const stop: EventKind = { ...pause, window: "", auto_resume: false };
  const interrupted: EventKind = { kind: "turn_finished", outcome: "interrupted", usage };
  const list = entries(pause, interrupted, stop);
  assert.deepEqual(kinds(list), ["pause"]);
  const entry = { ...only(list, "pause"), at: at(13, 38) };
  assert.equal(paused(entry, "Work Claude", today), "Work Claude hit its 5-hour limit, so the thread paused at 13:38. It won't pick up by itself.");
  assert.equal(
    paused({ ...entry, auto: true }, "Work Claude", today),
    "Work Claude hit its 5-hour limit, so the thread paused at 13:38. It picks up by itself at 14:30.",
  );
  assert.equal(only(entries(pause, interrupted, { kind: "resumed" }, started), "pause").resumed, 2 * 60_000);
});

test("you stopping it is a line, and a limit stopping it isn't a second one", () => {
  assert.deepEqual(kinds(entries(started, { kind: "turn_finished", outcome: "interrupted", usage })), ["stopped"]);
});

test("a subthread's end joins the line that started it", () => {
  const list = entries({ kind: "subthread_started", thread: "t", title: "T" }, note("x"), { kind: "subthread_finished", thread: "t", summary: "Done." });
  assert.deepEqual(kinds(list), ["subthread", "note"]);
  assert.equal(only(list, "subthread").summary, "Done.");
});

test("only the latest pull request event can be acted on, until somebody starts on it", () => {
  const pr = { number: 1, url: "https://x.test/1", state: "open", checks: "failing", changes_requested: false } as const;
  const list = entries({ kind: "pr_changed", pr, note: "a" }, { kind: "pr_changed", pr, note: "b" });
  assert.deepEqual(list.map((entry) => entry.is === "pr" && entry.open), [false, true]);
  assert.equal(only(entries({ kind: "pr_changed", pr, note: "a" }, started), "pr").open, false);
  assert.equal(needsFix(pr), true);
  assert.equal(needsFix({ ...pr, state: "merged" }), false);
  assert.equal(pullRequest({ ...pr, number: 482, state: "draft", checks: "passing" }), "Draft pull request #482, checks pass.");
});

test("an entry is only drawn again when something about it changed", () => {
  const before = log(started, step("1", "read", "a"), said("m"), step("2", "run", "b", { status: "running" }));
  const after = [...before, { seq: 5, at_ms: 5, ...step("2", "run", "b") } as Event];
  const revs = (events: Event[]) => new Map(build(events).map((entry) => [entry.key, entry.rev]));
  const [a, b] = [revs(before), revs(after)];
  assert.deepEqual([...a.keys()], [...b.keys()]);
  assert.deepEqual([...a.keys()].filter((key) => a.get(key) !== b.get(key)), ["4"]);
});

test("a kind this version doesn't know is said, not dropped", () => {
  assert.deepEqual(kinds(entries({ kind: "teleported" } as unknown as EventKind)), ["note"]);
});

test("agent messages show the time when it has moved on", () => {
  const list = build([
    { seq: 1, at_ms: 0, kind: "user_message", id: "u", content: [], device: "phone" },
    { seq: 2, at_ms: 60_000, ...said("a") } as Event,
    { seq: 3, at_ms: 13 * 60_000, ...said("b") } as Event,
  ]);
  assert.deepEqual(list.map((entry) => entry.is === "message" && entry.timed), [true, false, true]);
});

test("the line under the title follows meh-proto's order of states", () => {
  const base = { question: null, waiting_since_ms: null, running: false, paused_until_ms: null, auto_resume: true, failed: false, pr: null } as unknown as Summary;
  const now = at(14, 0);
  const events: Event[] = [{ seq: 1, at_ms: at(13, 46), kind: "turn_started" }];
  assert.equal(stateLine(base, events, now), "Started 14 minutes ago.");
  assert.equal(stateLine({ ...base, running: true }, events, now), "Running for 14 minutes.");
  assert.equal(stateLine({ ...base, running: true, question: "q", waiting_since_ms: at(13, 54) }, events, now), "Waiting for you for 6 minutes.");
  assert.equal(stateLine({ ...base, paused_until_ms: at(14, 30) }, events, now), "Paused until 14:30.");
  assert.equal(stateLine({ ...base, failed: true }, events, now), "The last turn failed. Started 14 minutes ago.");
});

test("small sentences", () => {
  assert.equal(modelChanged({ model: "claude-sonnet-5-5", effort: "medium" }, names), "Switched to Sonnet, medium effort.");
  assert.equal(modelChanged({ model: "gpt-9" }, names), "Switched to gpt-9.");
  const failed = { id: "1", action: "search", subject: "x", status: "failed" } as const;
  assert.equal(words(stepLine(failed, false)), "Searched for `x`. It failed.");
});
