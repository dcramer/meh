import assert from "node:assert/strict";
import { test } from "node:test";
import type { Names } from "../src/bridge.ts";
import { type ItemOf, type Turn, needsFix } from "../src/items.ts";
import type { Block, EventKind, PullRequest, Step, Summary } from "../src/proto.ts";
import { spent } from "../src/time.ts";
import { Turns } from "../src/turns.ts";
import { answered, facts, gallery, lastSentence, latest, madeBy, modelChanged, nothingForYou, paused, pullRequest, stateLine, status, stepLine, stepsSentence, testResult, waiting } from "../src/words.ts";
import { MINUTE, finished, log, replied, said, started, step, turnsOf, words, you } from "./log-of.ts";

const names: Names = {
  devices: { phone: "your phone" },
  profiles: { p: { agent: "Claude", name: "Work Claude" } },
  models: { "claude-sonnet-5-5": "Sonnet" },
};
const at = (hours: number, minutes: number) => new Date(2026, 2, 4, hours, minutes).getTime();
const today = at(9, 0);
const calm = { thinking: false, trouble: "" };

const sentence = (...kinds: EventKind[]) => {
  const [group, ...more] = turnsOf(...kinds).all.flatMap((turn) => turn.items).filter((item): item is ItemOf<"steps"> => item.is === "steps");
  assert.equal(more.length, 0);
  return words(stepsSentence(group!.steps, group!.helper));
};
const line = (action: Step["action"], subject: string, more: Partial<Step> = {}) => words(stepLine({ id: "1", action, subject, status: "done", ...more }));
const result = (text: string): { result: Block[] } => ({ result: [{ type: "text", text }] });

test("the sentence says what the steps did, in the order they started", () => {
  assert.equal(
    sentence(
      step("1", "read", "src/auth/refresh.rs"),
      step("2", "search", "refresh_token"),
      step("3", "edit", "src/auth/refresh.rs", { files: [{ path: "src/auth/refresh.rs", added: 18, removed: 6 }] }),
    ),
    "Read `refresh.rs`, searched for `refresh_token`, edited `refresh.rs` +18 −6.",
  );
});

test("the same file read twice is one file, and edits to several add up", () => {
  const edit = (id: string, path: string) => step(id, "edit", path, { files: [{ path, added: 2, removed: 1 }] });
  assert.equal(
    sentence(step("1", "read", "a.rs"), step("2", "read", "a.rs"), edit("3", "a.rs"), edit("4", "b.rs"), edit("5", "a.rs")),
    "Read `a.rs`, edited 2 files +6 −3.",
  );
});

test("a command that is still going is in the present tense, until its turn ends", () => {
  const list: EventKind[] = [started, step("1", "read", "a"), step("2", "run", "cargo test", { status: "running" })];
  assert.equal(sentence(...list), "Read `a`, running `cargo test`.");
  assert.equal(sentence(...list, finished), "Read `a`, ran `cargo test`. 1 step didn't finish.");
  assert.equal(sentence(started, step("2", "run", "ls", { status: "running" }), finished), "Ran `ls`. It didn't finish.");
});

test("failures are said in words", () => {
  assert.equal(sentence(step("1", "run", "cargo build", { status: "failed" })), "Ran `cargo build`. It failed.");
  assert.equal(sentence(step("1", "read", "a"), step("2", "run", "b", { status: "failed" })), "Read `a`, ran `b`. 1 step failed.");
});

test("a command's exit code is said as it is", () => {
  const missing = (id: string) => step(id, "run", "ls x", { status: "failed", ...result("Exit code 2\nls: x: No such file") });
  assert.equal(sentence(missing("1")), "Ran `ls x`. It ended with exit code 2.");
  assert.equal(sentence(step("1", "read", "a"), missing("2")), "Read `a`, ran `ls x`. 1 command ended with exit code 2.");
  assert.equal(sentence(missing("1"), missing("2"), step("3", "run", "b", { status: "failed" })), "Ran 3 commands. 2 commands ended with an exit code. 1 step failed.");
});

test("a long or many-line command is cut to fit the sentence", () => {
  assert.equal(sentence(step("1", "run", "cat <<E\nhello\nE")), "Ran `cat <<E…`.");
  assert.ok(sentence(step("1", "run", "x".repeat(500))).length < 100);
});

test("other tools are named for people, and a description isn't shown as code", () => {
  assert.equal(sentence(step("1", "other", "bench-tools.refresh")), "Used Bench tools.");
  assert.equal(sentence(step("1", "other", "Find refresh callers")), "Used “Find refresh callers”.");
  assert.equal(sentence(step("1", "other", "")), "Used a tool.");
  assert.equal(sentence(step("1", "other", "linear.get_issue"), step("2", "other", "linear.list_issues")), "Used Linear 2 times.");
});

test("a helper's steps are said to be its own", () => {
  const helper = "Find callers";
  assert.equal(sentence(step("1", "read", "a", { helper }), step("3", "read", "c", { helper })), "A helper, Find callers, read 2 files.");
});

test("a step's own line names files and tools the way people do", () => {
  assert.equal(line("other", "linear.get_issue"), "Linear: get issue");
  assert.equal(line("other", "claude_ai_Linear.getIssue"), "Linear: get issue");
  assert.equal(line("edit", "/home/you/src/Settings.tsx", { status: "running" }), "Editing `Settings.tsx`");
  assert.equal(line("run", "npm test", result("Tests: 48 passed, 48 total")), "Ran `npm test`. All 48 tests pass.");
  assert.equal(line("search", "x", { status: "failed" }), "Searched for `x`. It failed.");
  const [, file] = stepLine({ id: "1", action: "read", subject: "/home/you/a.ts", status: "done" });
  assert.deepEqual(file, { code: "a.ts", title: "/home/you/a.ts" });
});

test("test results are read from what the runner printed", () => {
  assert.equal(testResult("test result: ok. 4 passed; 0 failed; 0 ignored\ntest result: ok. 3 passed; 0 failed"), "All 7 tests pass.");
  assert.equal(testResult("===== 1 failed, 5 passed in 0.31s ====="), "1 of 6 tests failed.");
  assert.equal(testResult("Tests:       12 passed, 12 total"), "All 12 tests pass.");
  assert.equal(testResult("      Tests  1 passed (1)"), "The test passes.");
  assert.equal(testResult("ℹ pass 9\nℹ fail 2"), "2 of 11 tests failed.");
  assert.equal(testResult("I think 4 passed and 2 failed"), null);
});

const edit = (id: string, path: string) => step(id, "edit", path, { files: [{ path, added: 5, removed: 2 }] });
const work = [you("a"), started, step("1", "read", "a"), step("2", "read", "b"), edit("3", "a"), edit("4", "b"), step("5", "run", "x"), step("6", "run", "y")];

test("a turn that's going counts its time, its steps and its plan", () => {
  const plan: EventKind = { kind: "plan", items: [{ text: "a", status: "done" }, { text: "b", status: "doing" }] };
  const turn = turnsOf(...work).last!;
  assert.equal(status(turn, calm, MINUTE + 48_000), "Working for 48s, 6 steps.");
  assert.equal(status(turnsOf(you("a"), started, plan).last!, calm, 2 * MINUTE), "Working for 1m 00s, 1 of 2 done.");
  assert.equal(status(turn, { ...calm, thinking: true }, 2 * MINUTE), "Working for 1m 00s, 6 steps. Thinking.");
  assert.equal(status(turn, { ...calm, trouble: "Claude is overloaded. Trying again." }, 2 * MINUTE), "Working for 1m 00s, 6 steps. Claude is overloaded. Trying again.");
});

test("a turn that waits for you or for a limit says that instead", () => {
  const asked: EventKind = { kind: "asked", id: "q", question: "Which?", choices: [], pick: null };
  assert.equal(status(turnsOf(you("a"), started, asked).last!, calm, 0), "Waiting for your answer.");
  const pause: EventKind = { kind: "paused", window: "5-hour", until_ms: at(14, 30), auto_resume: true };
  assert.equal(status(turnsOf(you("a"), started, pause).last!, calm, today), "Waiting for a limit until 14:30.");
});

const factsOf = (turn: Turn) => facts(turn).map(({ said }) => words(said));

test("a turn that took no time says so without counting it", () => {
  const turns = new Turns();
  for (const event of log(you("a"), started, said("m"), finished)) turns.apply({ ...event, at_ms: 0 });
  assert.deepEqual(factsOf(turns.last!), ["under 1s"]);
});

test("the facts under a reply are how long it took, what changed, checks, the pull request and subthreads", () => {
  assert.deepEqual(factsOf(turnsOf(you("a"), started, said("m"), finished).last!), ["2m 00s"]);
  const pr: PullRequest = { number: 91, url: "https://x.test/91", state: "draft", checks: "passing", changes_requested: false };
  const sub: EventKind = { kind: "subthread_started", thread: "t", title: "Write a test" };
  const all = turnsOf(...work, sub, { kind: "pr_changed", pr, note: "" }, said("m"), finished).last!;
  assert.deepEqual(factsOf(all), ["10m 00s", "2 files +10 −4", "checks pass", "draft #91", "1 subthread"]);
  assert.deepEqual(facts(all).map(({ opens }) => opens ?? null), [null, "changes", null, "pr", "subthread"]);
  const merged = turnsOf(you("a"), started, edit("1", "src/a.rs"), { kind: "pr_changed", pr: { ...pr, state: "merged" }, note: "" }, said("m"), finished).last!;
  assert.deepEqual(factsOf(merged), ["4m 00s", "`a.rs` +5 −2", "merged #91"]);
  assert.deepEqual(factsOf(turnsOf(you("a"), started, step("1", "run", "a", { status: "failed" }), said("m"), finished).last!), ["3m 00s", "1 step failed"]);
});

test("a turn with nothing for you says what woke it, and how long after the last one", () => {
  const woken = (...before: EventKind[]) => {
    const turns = turnsOf(...before, { kind: "wait_over", id: "w", end: "happened", note: "Checks on #91 passed." }, started, finished);
    return nothingForYou(turns.last!);
  };
  assert.equal(woken(), "Checks on #91 passed. Nothing needed you.");
  assert.equal(woken(you("a"), started, said("m"), finished), "2 minutes later: checks on #91 passed. Nothing needed you.");
});

test("the latest sentence is the last one that's finished", () => {
  const live = (text: string) => lastSentence(text, true);
  assert.equal(live("The limiter uses"), null);
  assert.equal(live("The limiter uses Redis."), null);
  assert.equal(live("The limiter uses Redis. I'll"), "The limiter uses Redis.");
  assert.equal(live("It's in v1.2 of a.rs now"), null);
  assert.equal(live("First.\n\nSecond one\n\nThi"), "Second one");
  assert.equal(live("Here it is.\n\n```ts\nconst a = 1. // no\n"), "Here it is.");
  assert.equal(live("Two things.\n\n- One is done\n- Tw"), "One is done");
  assert.equal(lastSentence("One. Two!", false), "Two!");
  assert.equal(lastSentence("One.\n\n```\ncode\n```\n", false), "One.");
  assert.equal(lastSentence("It wraps\nover lines. And ends", false), "And ends");
  assert.equal(lastSentence("```\ncode\n```", false), null);
});

test("the line under the status is the latest thing it said, or else the step it's on", () => {
  const line = (...kinds: EventKind[]) => words(latest(turnsOf(you("a"), started, ...kinds).last!) ?? []);
  const run = step("1", "run", "npm test", { status: "running" });
  assert.equal(line(), "");
  assert.equal(line(run), "Running `npm test`");
  assert.equal(line(said("m", "I'll run the tests. They're slow."), run), "They're slow.");
  assert.equal(line(said("m", "Before."), replied("r"), run), "Running `npm test`");
});

test("what it waits for says until when", () => {
  const wait = { id: "w", for: { what: "checks" }, text: "checks on #482", until_ms: at(18, 0) } as unknown as Parameters<typeof waiting>[0];
  assert.equal(waiting(wait, today), "Waiting for checks on #482, until 18:00.");
});

test("attachments say what made them", () => {
  const by = (action: Step["action"], subject: string) => words(madeBy({ id: "1", action, subject, status: "done" }));
  assert.equal(by("run", "cargo bench"), "From `cargo bench`");
  assert.equal(by("read", "docs/a.png"), "From `docs/a.png`");
  assert.equal(by("read", "/home/you/pictures/2026/show/a.png"), "From `…/show/a.png`");
  assert.equal(words(madeBy("show")), "");
});

test("a gallery says how many it has from where", () => {
  const block: Block = { type: "image", mime: "image/png", data: { base64: "" } };
  const pictures = (by: Step | string, n: number) => Array.from({ length: n }, (_, i) => ({ block, by, key: `${i}`, ref: { seq: 1, index: i } }));
  assert.equal(words(gallery(pictures("preview", 3))), "3 screenshots from Preview");
  assert.equal(words(gallery([...pictures("preview", 1), ...pictures({ id: "1", action: "run", subject: "cargo bench", status: "done" }, 2)])), "1 screenshot from Preview, 2 images from `cargo bench`");
  assert.equal(words(gallery(pictures("show", 2))), "2 images");
});

test("an answered question folds to what was chosen, where and when", () => {
  const asked = { question: "Which?", choices: ["A", "B"], answer: { text: "A", device: "phone", at: at(13, 15) } };
  assert.equal(words(answered(asked, "Claude", names, today)), "Claude asked, “Which?” You chose *A*, from your phone, at 13:15.");
  const own = { ...asked, answer: { text: "Neither", device: "gone", at: at(13, 15) } };
  assert.equal(words(answered(own, "Claude", names, today)), "Claude asked, “Which?” You said *“Neither”* at 13:15.");
});

test("a pause says whose limit, and whether it picks up by itself", () => {
  const pause = { window: "5-hour", until: at(14, 30), auto: true, resumed: null, over: false, at: at(13, 38) };
  assert.equal(paused(pause, "Work Claude", today), "Work Claude hit its 5-hour limit, so the thread paused at 13:38. It picks up by itself at 14:30.");
  assert.equal(paused({ ...pause, auto: false }, "Work Claude", today), "Work Claude hit its 5-hour limit, so the thread paused at 13:38. It won't pick up by itself.");
});

test("a dead sign-in says what to do, and later that it's over", () => {
  const signIn = "Sign in to Claude on linux-02 again";
  const pause = { window: "", until: 0, auto: false, signIn, resumed: null, over: false, at: at(13, 38) };
  assert.equal(paused(pause, "Work Claude", today), `${signIn}, and it carries on where it stopped.`);
  assert.equal(paused({ ...pause, resumed: at(13, 50), over: true }, "Work Claude", today), "Work Claude's sign-in stopped working. It picked up again at 13:50.");
});

test("only a pull request that's open can need fixing", () => {
  const pr: PullRequest = { number: 482, url: "https://x.test/1", state: "open", checks: "failing", changes_requested: false };
  assert.equal(needsFix(pr), true);
  assert.equal(needsFix({ ...pr, state: "merged" }), false);
  assert.equal(pullRequest({ ...pr, state: "draft", checks: "passing" }), "Draft pull request #482, checks pass.");
});

test("the line under the title follows meh-proto's order of states", () => {
  const base = { question: null, waiting_since_ms: null, running: false, paused_until_ms: null, auto_resume: true, failed: false, pr: null } as unknown as Summary;
  const now = at(14, 0);
  const times = { created: at(13, 46), started: at(13, 46) };
  assert.equal(stateLine(base, times, now), "Started at 13:46.");
  assert.equal(stateLine({ ...base, running: true }, times, now), "Running for 14 minutes.");
  assert.equal(stateLine({ ...base, running: true, question: "q", waiting_since_ms: at(13, 54) }, times, now), "Waiting for you since 13:54.");
  assert.equal(stateLine({ ...base, paused_until_ms: at(14, 30) }, times, now), "Paused until 14:30.");
  assert.equal(stateLine({ ...base, sign_in: "Sign in to Claude again", waiting_since_ms: at(13, 54) }, times, now), "Waiting for you to sign in.");
  assert.equal(stateLine({ ...base, failed: true }, times, now), "The last turn failed. Started at 13:46.");
});

test("small sentences", () => {
  assert.equal(modelChanged({ model: "claude-sonnet-5-5", effort: "medium" }, names), "Switched to Sonnet, medium effort.");
  assert.equal(modelChanged({ model: "gpt-9" }, names), "Switched to gpt-9.");
  assert.deepEqual([0, 48_900, 252_000, 3_900_000].map(spent), ["0s", "48s", "4m 12s", "1h 05m"]);
});
