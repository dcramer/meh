import assert from "node:assert/strict";
import { test } from "node:test";
import type { Block, EventKind, Names, Pause, PullRequest, Step, Summary } from "../src/proto.ts";
import { type ItemOf, type Turn, needsFix, stretches } from "../src/items.ts";
import { spent } from "../src/time.ts";
import { Turns } from "../src/turns.ts";
import { asks, gallery, goesOn, headline, latestLine, made, madeBy, modelChanged, nothingForYou, paused, pullRequest, quoted, repository, stateLine, status, stepLine, stepsSentence, testResult, took, unanswered, waiting, worked } from "../src/words.ts";
import { MINUTE, finished, log, said, started, step, turnsOf, words, you } from "./log-of.ts";

const names: Names = {
  devices: { phone: "your phone" },
  profiles: { p: { agent: "Claude", name: "Work Claude" } },
  models: { p: { "claude-sonnet-5-5": "Sonnet" } },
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

test("the sentence says what the steps did, in the order they started", () => {
  assert.equal(
    sentence(
      step("1", "read", "src/auth/refresh.rs"),
      step("2", "search", "refresh_token"),
      step("3", "edit", "src/auth/refresh.rs", { files: [{ path: "src/auth/refresh.rs", added: 18, removed: 6 }] }),
    ),
    "Read `refresh.rs`, searched for `refresh_token`, edited `refresh.rs` +18 −6",
  );
});

test("the same file read twice is one file, and edits to several add up", () => {
  const edit = (id: string, path: string) => step(id, "edit", path, { files: [{ path, added: 2, removed: 1 }] });
  assert.equal(
    sentence(step("1", "read", "a.rs"), step("2", "read", "a.rs"), edit("3", "a.rs"), edit("4", "b.rs"), edit("5", "a.rs")),
    "Read `a.rs`, edited 2 files +6 −3",
  );
});

test("a command that is still going is in the present tense, until its turn ends", () => {
  const list: EventKind[] = [started, step("1", "read", "a"), step("2", "run", "cargo test", { status: "running" })];
  assert.equal(sentence(...list), "Read `a`, running `cargo test`");
  assert.equal(sentence(...list, finished), "Read `a`, ran `cargo test`. 1 step didn't finish.");
  assert.equal(sentence(started, step("2", "run", "ls", { status: "running" }), finished), "Ran `ls`. It didn't finish.");
});

test("failures are said in words", () => {
  assert.equal(sentence(step("1", "run", "cargo build", { status: "failed" })), "Ran `cargo build`. It failed.");
  assert.equal(sentence(step("1", "read", "a"), step("2", "run", "b", { status: "failed" })), "Read `a`, ran `b`. 1 step failed.");
});

test("a command's exit code is said as it is", () => {
  const missing = (id: string) => step(id, "run", "ls x", { status: "failed", brief: { exit_code: 2 } });
  assert.equal(sentence(missing("1")), "Ran `ls x`. It ended with exit code\u00a02.");
  assert.equal(sentence(step("1", "read", "a"), missing("2")), "Read `a`, ran `ls x`. 1 command ended with exit code\u00a02.");
  assert.equal(sentence(missing("1"), missing("2"), step("3", "run", "b", { status: "failed" })), "Ran 3 commands. 2 commands ended with an exit code. 1 step failed.");
});

test("a long or many-line command is cut to fit the sentence", () => {
  assert.equal(sentence(step("1", "run", "cat <<E\nhello\nE")), "Ran `cat <<E…`");
  assert.ok(sentence(step("1", "run", "x".repeat(500))).length < 100);
  assert.equal(sentence(step("1", "run", "cat <<E\nhello\nE", { status: "failed" })), "Ran `cat <<E…` It failed.");
  assert.equal(line("run", "cat <<E\nhello\nE", { status: "failed" }), "Ran `cat <<E…` It failed.");
});

test("only what changed is counted", () => {
  const edited = (added: number, removed: number) => sentence(step("1", "edit", "a", { files: [{ path: "a", added, removed }] }));
  assert.equal(edited(9, 0), "Edited `a` +9");
  assert.equal(edited(0, 3), "Edited `a` −3");
  assert.equal(edited(0, 0), "Edited `a`");
});

test("other tools are named for people, and a description isn't shown as code", () => {
  assert.equal(sentence(step("1", "other", "bench-tools.refresh")), "Used Bench tools");
  assert.equal(sentence(step("1", "other", "Find refresh callers")), "Used “Find refresh callers”");
  assert.equal(sentence(step("1", "other", "")), "Used a tool");
  assert.equal(sentence(step("1", "other", "linear.get_issue"), step("2", "other", "linear.list_issues")), "Used Linear 2 times");
});

test("a helper's steps are said to be its own", () => {
  const helper = "Find callers";
  assert.equal(sentence(step("1", "read", "a", { helper }), step("3", "read", "c", { helper })), "A helper, Find callers, read 2 files");
});

test("a step's own line names files and tools the way people do", () => {
  assert.equal(line("other", "linear.get_issue"), "Linear: get issue");
  assert.equal(line("other", "Linear.getIssue"), "Linear: get issue");
  assert.equal(line("edit", "/home/you/src/Settings.tsx", { status: "running" }), "Editing `Settings.tsx`");
  assert.equal(line("run", "npm test", { brief: { tests: { passed: 48, failed: 0 } } }), "Ran `npm test`. All 48 tests pass.");
  assert.equal(line("search", "x", { status: "failed" }), "Searched for `x`. It failed.");
  const [, file] = stepLine({ id: "1", action: "read", subject: "/home/you/a.ts", status: "done" });
  assert.deepEqual(file, { code: "a.ts", title: "/home/you/a.ts" });
});

test("tests that ran are counted together", () => {
  const ran = (passed: number, failed = 0) => testResult({ id: "1", action: "run", subject: "x", status: "done", brief: { tests: { passed, failed } } });
  assert.equal(ran(7), "All 7 tests pass.");
  assert.equal(ran(1), "The test passes.");
  assert.equal(ran(5, 1), "1 of 6 tests failed.");
  assert.equal(testResult({ id: "1", action: "run", subject: "x", status: "done" }), null);
});

const edit = (id: string, path: string) => step(id, "edit", path, { files: [{ path, added: 5, removed: 2 }] });
const work = [you("a"), started, step("1", "read", "a"), step("2", "read", "b"), edit("3", "a"), edit("4", "b"), step("5", "run", "x"), step("6", "run", "y")];

test("a turn that's going says for how long", () => {
  const turn = turnsOf(...work).last!;
  assert.equal(status(turn, calm, MINUTE + 48_000), "Working for 48s.");
  assert.equal(status(turn, { ...calm, thinking: true }, 2 * MINUTE), "Working for 1m 00s. Thinking.");
  assert.equal(status(turn, { ...calm, trouble: "Claude is overloaded. Trying again." }, 2 * MINUTE), "Working for 1m 00s. Claude is overloaded. Trying again.");
});

test("a turn that waits for you says that instead", () => {
  const asked: EventKind = { kind: "asked", id: "q", question: "Which?", choices: [], pick: null };
  assert.equal(status(turnsOf(you("a"), started, asked).last!, calm, 0), "Waiting for your answer.");
});

const workedOf = (turn: Turn) => stretches(turn).map(worked);
const madeOf = (turn: Turn) => made(turn).map(({ said }) => words(said));

test("folded work says how long it took, how many steps, and how many failed", () => {
  const turns = new Turns();
  for (const event of log(you("a"), started, said("m"), finished)) turns.apply({ ...event, at_ms: 0 });
  assert.deepEqual(workedOf(turns.last!), ["Worked for less than 1s"]);
  assert.deepEqual(workedOf(turnsOf(...work, said("m"), finished).last!), ["Worked for 8m 00s, 6 steps"]);
  assert.deepEqual(workedOf(turnsOf(you("a"), started, step("1", "run", "a", { status: "failed" }), said("m"), finished).last!), ["Worked for 3m 00s, 1 step, 1 failed"]);
});

test("under a reply is what changed, the pull request with its checks, and subthreads", () => {
  assert.deepEqual(madeOf(turnsOf(you("a"), started, said("m"), finished).last!), []);
  const pr: PullRequest = { number: 91, url: "https://x.test/91", state: "draft", checks: "passing", changes_requested: false };
  const sub: EventKind = { kind: "subthread_started", thread: "t", title: "Write a test" };
  const over: EventKind = { kind: "subthread_finished", thread: "t", title: "Write a test", summary: "Wrote it.", end: "finished" };
  assert.deepEqual(madeOf(turnsOf(...work, sub, said("m"), finished).last!), ["2 files +10 −4"], "it's still in the conversation");
  const all = turnsOf(...work, sub, over, { kind: "pr_changed", pr, note: "" }, said("m"), finished).last!;
  assert.deepEqual(madeOf(all), ["2 files +10 −4", "Draft #91, checks pass", "1 subthread"]);
  assert.deepEqual(made(all).map(({ opens }) => opens), ["changes", "pr", "subthread"]);
  const merged = turnsOf(you("a"), started, edit("1", "src/a.rs"), { kind: "pr_changed", pr: { ...pr, state: "merged" }, note: "" }, said("m"), finished).last!;
  assert.deepEqual(madeOf(merged), ["`a.rs` +5 −2", "Merged #91"]);
});

test("a subthread's time is in minutes, or seconds once it's done", () => {
  const thread = { thread: "t", title: "T", began: 0, ended: null, end: "finished" as const, waitsForYou: false, said: "", now: null, shownIn: "" };
  const times = [[null, 40_000], [null, 4.5 * MINUTE], [40_000, 0], [72 * MINUTE, 0]] as const;
  assert.deepEqual(times.map(([ended, now]) => took({ ...thread, ended }, now)), ["", "4m", "40s", "1h 12m"]);
});

test("what it told another thread is quoted, up to a line", () => {
  assert.equal(quoted("\nUse the .deb.\n\nIt has the updater."), "“Use the .deb.”");
  const long = quoted("word ".repeat(60));
  assert.ok(long.endsWith("word…”") && long.length < 125, long);
});

test("a pull request's repository is in its address", () => {
  assert.deepEqual(["https://github.com/acme/api/pull/91", "https://x.test/91"].map(repository), ["acme/api", ""]);
});

test("a turn with nothing for you says what woke it, and how long after the last one", () => {
  const woken = (...before: EventKind[]) => {
    const turns = turnsOf(...before, { kind: "wait_over", id: "w", end: "happened", note: "Checks on #91 passed." }, started, finished);
    return nothingForYou(turns.last!);
  };
  assert.equal(woken(), "Checks on #91 passed. Nothing needed you.");
  assert.equal(woken(you("a"), started, said("m"), finished), "2 minutes later: checks on #91 passed. Nothing needed you.");
});

test("what it goes on with by itself says when, as far as it's known", () => {
  assert.equal(goesOn({ id: "c", text: "Look at the checks again", at_ms: at(18, 0) }, today), "Carries on at 18:00: Look at the checks again");
  assert.equal(goesOn({ id: "c", at_ms: at(18, 0) }, today), "Carries on at 18:00.");
  assert.equal(goesOn({ id: "c", text: "Look again" }, today), "Carries on later: Look again");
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

test("a gallery says where its pictures are from, and nothing when it doesn't know", () => {
  const block: Block = { type: "image", mime: "image/png", data: { base64: "" } };
  const pictures = (by: Step | string, n: number) => Array.from({ length: n }, (_, i) => ({ block, by, key: `${i}`, ref: { seq: 1, index: i } }));
  assert.equal(words(gallery(pictures("preview", 3))), "3 screenshots from Preview");
  assert.equal(words(gallery([...pictures("preview", 1), ...pictures({ id: "1", action: "run", subject: "cargo bench", status: "done" }, 2)])), "1 screenshot from Preview, 2 images from `cargo bench`");
  assert.equal(words(gallery(pictures("show", 2))), "");
});

test("a folded question is the sentence that asks", () => {
  assert.equal(asks("sqlx 0.9 has no offline mode (see `ci.yml`). How should I handle it?"), "How should I handle it?");
  assert.equal(asks("# Tabs\n\n- One is broken.\n\n**Which first?**\n\nTake your time."), "**Which first?**");
  assert.equal(asks("Tell me the branch. I'll wait."), "Tell me the branch.");
});

const apart = (paragraph: string) => {
  const span = headline(paragraph);
  return span && [paragraph.slice(0, span.from), paragraph.slice(span.from, span.to), paragraph.slice(span.next)];
};
const reasons = "The old tabs are linked from many pages. ".repeat(5);

test("only what a paragraph asks is its headline", () => {
  assert.deepEqual(apart("Which first? (The tabs, or the links?)"), ["", "Which first? (The tabs, or the links?)", ""]);
  assert.deepEqual(apart("sqlx 0.9 has no offline mode. How should I handle it?"), ["sqlx 0.9 has no offline mode. ", "How should I handle it?", ""]);
  assert.deepEqual(apart(`${reasons}Which first?`), [reasons, "Which first?", ""]);
  assert.deepEqual(apart(`Which first? ${reasons}`), ["", "Which first?", reasons]);
  assert.deepEqual(apart(`${reasons}Which first? I'd start with the tabs.`), [reasons, "Which first?", "I'd start with the tabs."]);
  assert.deepEqual(apart(`${reasons}The tabs? Or the links?`), [reasons, "The tabs? Or the links?", ""]);
  assert.deepEqual(apart(`${reasons}Is it tabs vs. links?`), [reasons, "Is it tabs vs. links?", ""]);
});

test("what asks nothing, or asks at length, has no headline", () => {
  assert.equal(headline("Before I go on, here's what I found."), null);
  assert.equal(headline(reasons), null);
  assert.equal(headline(`Should I move ${"the tabs and ".repeat(20)}the links?`), null);
});

test("a question it stopped asking says so", () => {
  assert.equal(words(unanswered("Which?", "Claude")), "Claude asked, “Which?” It stopped before you answered.");
});

test("a pause says whose limit, and whether it picks up by itself", () => {
  const pause = { window: "5-hour", until: at(14, 30), auto: true, resumed: null, over: false, at: at(13, 38) };
  assert.equal(paused(pause, "Work Claude", today), "Work Claude hit its 5-hour limit, so the thread paused at 13:38. It'll pick up on its own at 14:30.");
  const tries = { ...pause, window: "", tries: true };
  assert.equal(paused(tries, "Codex", today), "Codex hit its limit, so the thread paused at 13:38. OpenAI doesn't say when it resets, so meh tries again at 14:30, or when you send something.");
  assert.equal(paused({ ...tries, auto: false }, "Codex", today), "Codex hit its limit, so the thread paused at 13:38. It won't pick up until you send something.");
  assert.equal(paused({ ...pause, auto: false }, "Work Claude", today), "Work Claude hit its 5-hour limit, so the thread paused at 13:38. It won't pick up until you send something.");
});

test("a turn that was cut off says by what, and that it picks up", () => {
  const pause = { window: "", until: 0, auto: true, cutOff: "meh", resumed: null, over: false, at: at(13, 38) } as const;
  assert.equal(paused(pause, "Work Claude", today), "meh restarted while this was running, at 13:38. It'll pick up on its own.");
  assert.equal(paused({ ...pause, auto: false }, "Work Claude", today), "meh restarted while this was running, at 13:38. It won't pick up until you send something.");
  assert.equal(paused({ ...pause, cutOff: "agent", resumed: at(13, 39), over: true }, "Work Claude", today), "The agent stopped unexpectedly at 13:38. It picked up again at 13:39.");
});

test("a dead sign-in says what to do, and later that it's over", () => {
  const signIn = "Sign in to Claude on linux-02 again";
  const pause = { window: "", until: 0, auto: false, signIn, resumed: null, over: false, at: at(13, 38) };
  assert.equal(paused(pause, "Work Claude", today), `${signIn}, and it carries on.`);
  assert.equal(paused({ ...pause, resumed: at(13, 50), over: true }, "Work Claude", today), "Work Claude's sign-in stopped working. It picked up again at 13:50.");
});

test("the latest line is the last one with words, as someone would read it", () => {
  assert.equal(latestLine("one\n  \x1b[32mok\x1b[0m  clippy  10.0 s \n\n  \n"), "ok  clippy  10.0 s");
  assert.equal(latestLine(" \n"), "");
});

test("only a pull request that's open can need fixing", () => {
  const pr: PullRequest = { number: 482, url: "https://x.test/1", state: "open", checks: "failing", changes_requested: false };
  assert.equal(needsFix(pr), true);
  assert.equal(needsFix({ ...pr, state: "merged" }), false);
  assert.equal(pullRequest({ ...pr, state: "draft", checks: "passing" }), "Draft pull request #482, checks pass.");
});

test("the line under the title says what the thread needs, then what it does", () => {
  const base: Summary = { seq: 9, title: "Fix race", profile: "p", now: { needs: null, doing: { is: "over" }, failed: false }, waiting_since_ms: null, background: 0, pr: null };
  const now = at(14, 0);
  const times = { created: at(13, 46), started: at(13, 46), background: at(13, 41) };
  const line = (is: Partial<Summary["now"]>, more: Partial<Summary> = {}, since = times) => stateLine({ ...base, ...more, now: { ...base.now, ...is } }, since, now);
  assert.equal(line({}), "Started at 13:46.");
  assert.equal(line({ failed: true }), "The last turn failed. Started at 13:46.");
  assert.equal(line({ doing: { is: "working", how: "turn" } }), "Running for 14 minutes.");
  assert.equal(line({ doing: { is: "starting" }, failed: true }), "About to start.");
  assert.equal(line({ doing: { is: "later", how: { held: "update" } }, failed: true }), "Queued until its device updates.");
  assert.equal(line({ doing: { is: "later", how: { held: "limit" } } }), "Queued behind another thread.");

  const since = { waiting_since_ms: at(13, 54) };
  assert.equal(line({ needs: "answer", doing: { is: "working", how: "turn" } }, since), "Waiting for you since 13:54.");
  assert.equal(line({ needs: "sign_in", doing: { is: "later", how: "after_you" } }, since), "Waiting for you to sign in.");

  const paused = (why: Pause["why"], goes_on = true) => line({ doing: { is: "later", how: { paused: { until_ms: at(14, 30), why, goes_on } } } });
  assert.equal(paused("limit"), "Paused until 14:30.");
  assert.equal(paused("limit_without_a_time"), "Paused. It tries again at 14:30.");
  assert.equal(paused("cut_off"), "Cut off. It'll pick up on its own.");
  assert.equal(paused("cut_off", false), "Paused.");

  const pr: PullRequest = { number: 482, url: "https://x.test/1", state: "merged", checks: "passing", changes_requested: false };
  const waits: Summary["now"]["doing"] = { is: "later", how: { waiting: { first_ms: at(14, 30) } } };
  assert.equal(line({ doing: waits }, { pr }), "Waiting until 14:30. Pull request #482 is merged. Started at 13:46.");
  assert.equal(line({ doing: waits, failed: true }), "The last turn failed. Waiting until 14:30. Started at 13:46.");
  assert.equal(line({ doing: { is: "later", how: { wake_up: { first_ms: null } } } }), "It goes on later. Started at 13:46.");
  assert.equal(line({ failed: true }, { pr }), "Pull request #482 is merged. Started at 13:46.");

  const behind = { doing: { is: "working", how: "background" } } as const;
  assert.equal(line(behind, { background: 1 }), "Running something in the background for 19 minutes.");
  assert.equal(line(behind, { background: 1 }, { ...times, background: null! }), "Running something in the background.");
  assert.equal(line(behind, { background: 2 }), "Running 2 things in the background for 19 minutes.");
});

test("small sentences", () => {
  const switched = (model: string, effort?: string, profile = "p") => modelChanged(effort ? { model, effort } : { model }, profile, names);
  assert.equal(switched("claude-sonnet-5-5", "medium"), "Switched to Sonnet, medium effort.");
  assert.equal(switched("claude-sonnet-5-5", "xhigh"), "Switched to Sonnet, extra high effort.");
  assert.equal(switched("claude-sonnet-5-5", undefined, "home"), "Switched to claude-sonnet-5-5.");
  assert.equal(switched("opus"), "Switched to Opus.");
  assert.equal(switched("default"), "Switched to Default model.");
  assert.deepEqual([0, 48_900, 252_000, 3_900_000].map(spent), ["0s", "48s", "4m 12s", "1h 05m"]);
});
