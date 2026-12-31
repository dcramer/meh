import assert from "node:assert/strict";
import { test } from "node:test";
import type { Block, EventKind, Names, PullRequest, Step } from "../src/proto.ts";
import { type PlacedStep, type Turn, needsFix, runningNow, stretches } from "../src/items.ts";
import { clock, spent } from "../src/time.ts";
import { Turns } from "../src/turns.ts";
import { asks, gallery, headline, inlineStatusParts, lastOutput, latest, liveThought, made, madeBy, modelChanged, paused, pullRequest, quoted, setsGoal, status, stepLine, testResult, running, took, unanswered, waitingLine, waitingSummary, waitingTime, waitingTooltip, whyNotGoing, worked } from "../src/formatters.ts";
import { PR } from "../src/pr-status.ts";
import { prIconOf } from "../src/pr-view.ts";
import { prints, pulls } from "./from-rust.ts";
import { MINUTE, finished, log, said, started, step, turnsOf, words, you, reduced } from "./log-of.ts";

const names: Names = {
  devices: { phone: "your phone" },
  profiles: { p: { agent: "Claude", name: "Work Claude", has_key: false } },
  models: { p: { "claude-sonnet-5-5": "Sonnet" } },
};
const at = (hours: number, minutes: number) => new Date(2026, 2, 4, hours, minutes).getTime();
const today = at(9, 0);
const calm = { trouble: "", isAway: false, cutOff: null };

const placed = (action: Step["action"], subject: string, more: Partial<PlacedStep> = {}): PlacedStep => ({ id: "1", action, subject, status: "done", seq: 1, began: null, took: null, pictures: [], its: [], ...more });
const line = (...step: Parameters<typeof placed>) => words(stepLine(placed(...step)));

test("a step's line says what it did, and to what", () => {
  assert.equal(line("read", "src/auth/refresh.rs"), "Read `refresh.rs`");
  assert.equal(line("read", "a.rs, b.rs"), "Read 2 files");
  assert.equal(line("read", "https://www.example.com/docs/"), "Read `example.com/docs`");
  assert.equal(line("edit", "src/a.rs", { files: [{ path: "src/a.rs", added: 18, removed: 6 }] }), "Edited `a.rs` +18 −6");
  assert.equal(line("edit", "a.rs", { files: [{ path: "a.rs", added: 2, removed: 0 }, { path: "b.rs", added: 1, removed: 0 }] }), "Edited 2 files +3");
});

test("what's searched for is code only if it's a pattern", () => {
  assert.equal(line("search", "refresh_token"), "Searched for `refresh_token`");
  assert.equal(line("search", "fn (refresh|renew) token"), "Searched for `fn (refresh|renew) token`");
  assert.equal(line("search", "how others fold steps"), "Searched for “how others fold steps”");
});

test("a command says what the agent runs it for, and is itself if that's not known", () => {
  const about = "Run the tests for scrolling";
  assert.equal(line("run", "node --test test/scroll.test.ts", { about }), about);
  assert.equal(line("run", "node --test test/scroll.test.ts", { about, brief: { tests: { passed: 3, failed: 1 } } }), `${about}. 1 of 4 tests failed.`);
  assert.equal(line("run", "npm test", { about: " " }), "Ran `npm test`");
});

test("a command that's still going is in the present tense, until it's cut off", () => {
  assert.equal(line("run", "cargo test", { status: "running" }), "Running `cargo test`");
  assert.equal(line("run", "ls", { status: "running", cutOff: true }), "Ran `ls`. It didn't finish.");
});

test("failures are said in words, and a command's exit code as it is", () => {
  assert.equal(line("run", "cargo build", { status: "failed" }), "Ran `cargo build`. It failed.");
  assert.equal(line("run", "ls x", { status: "failed", brief: { exit_code: 2 } }), "Ran `ls x`. It ended with exit code\u00a02.");
});

test("a command starts at its program, and has all that fits", () => {
  const ran = (subject: string) => line("run", subject).replace(/^Ran `|`$/g, "");
  assert.equal(ran("cargo clippy --locked --workspace"), "cargo clippy --locked --workspace");
  assert.equal(ran("env -u GIT_EDITOR RUST_LOG=debug cargo nextest run --locked"), "cargo nextest run --locked");
  assert.equal(ran("cd web/site && npm test -- login"), "npm test -- login");
  assert.equal(ran("cd web/site; npm test"), "npm test");
  assert.equal(ran("R=$(git rev-parse --show-toplevel); ls $R"), "R=$(git rev-parse --show-toplevel); ls $R");
  assert.equal(ran("cd web/site"), "cd web/site");
  assert.equal(ran("--help"), "--help");
  assert.equal(ran("cat <<E\nhello\nE"), "cat <<E…");
  assert.ok(ran("x".repeat(500)).length < 100);
  assert.equal(line("run", "cat <<E\nhello\nE", { status: "failed" }), "Ran `cat <<E…` It failed.");
});

test("only what changed is counted", () => {
  const changed = (added: number, removed: number) => madeOf(turnsOf(you("a"), started, step("1", "edit", "a", { files: [{ path: "a", added, removed }] }), said("m"), finished).last!);
  assert.deepEqual(changed(9, 0), ["`a` +9"]);
  assert.deepEqual(changed(0, 3), ["`a` −3"]);
  assert.deepEqual(changed(0, 0), []);
});

test("a helper is what it's for, and how many of its steps failed", () => {
  const its = [placed("read", "a"), placed("run", "b", { status: "failed", brief: { exit_code: 1 } }), placed("read", "c", { status: "failed" })];
  assert.equal(line("other", "Find callers", { its: its.slice(0, 1) }), "Helper: Find callers");
  assert.equal(line("other", "Find callers", { its }), "Helper: Find callers. 2 of 3 steps failed.");
  assert.equal(line("other", "Find callers", { its, status: "failed" }), "Helper: Find callers. It failed.");
  assert.equal(line("other", "", { its: its.slice(0, 1) }), "Helper");
});

test("a step's own line names files and tools the way people do", () => {
  assert.equal(line("other", "linear.get_issue"), "Linear: get issue");
  assert.equal(line("other", "Linear.getIssue"), "Linear: get issue");
  assert.equal(line("other", "Find refresh callers"), "Find refresh callers");
  assert.equal(line("other", ""), "Used a tool");
  assert.equal(line("edit", "/home/you/src/Settings.tsx", { status: "running" }), "Editing `Settings.tsx`");
  assert.equal(line("run", "npm test", { brief: { tests: { passed: 48, failed: 0 } } }), "Ran `npm test`. All 48 tests pass.");
  assert.equal(line("search", "x", { status: "failed" }), "Searched for `x`. It failed.");
  const [, file] = stepLine(placed("read", "/home/you/a.ts"));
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
  assert.equal(worked(stretches(turn)[0]!, turn, MINUTE + 48_000), "Working for 48s");
  assert.equal(worked(stretches(turn)[0]!, turn, 2 * MINUTE), "Working for 1m 00s");
});

test("on a device that's offline, a turn says only that", () => {
  assert.equal(status(turnsOf(...work).last!, { ...calm, isAway: true }), "Offline.");
  assert.equal(status(turnsOf(...work).last!, { ...calm, isAway: true, cutOff: "Can't reach atlas" }), "Can't reach atlas.");
});

test("what it does between steps is thinking, writing, or trying again", () => {
  const turns = turnsOf(...work);
  assert.equal(status(turns.last!, calm), "Thinking.");
  assert.equal(status(turns.last!, { ...calm, thought: "Checking the detail view" }), "Thinking.");
  assert.equal(liveThought(turns.last!, { ...calm, thought: "Checking the detail view" }), "Checking the detail view");
  assert.equal(liveThought(turns.last!, { ...calm, thought: "Checking", trouble: "Claude is overloaded. Trying again." }), "");
  assert.equal(status(turns.last!, { ...calm, thought: "Checking", trouble: "Claude is overloaded. Trying again." }), "Claude is overloaded. Trying again.");
  const reading = { id: "r1", action: "read" as const, subject: "src/session.rs", status: "running" as const };
  const editing = { id: "e1", action: "edit" as const, subject: "src/detail-v4.html", status: "running" as const };
  assert.equal(status(turns.last!, calm, reading), "Reading session.rs.");
  assert.equal(status(turns.last!, calm, editing), "Editing detail-v4.html.");
  assert.equal(status(turns.last!, calm, reading, false, 2), "Reading a file.");
  assert.equal(status(turns.last!, calm, reading, true, 1), "A helper is reading a file.");
  turns.hear({ live: "text", message: "m", append: "It" }, MINUTE);
  assert.equal(status(turns.last!, { ...calm, thought: "Checking" }), "Writing.");
  assert.equal(liveThought(turns.last!, { ...calm, thought: "Checking" }), "");
  const withHelper = turnsOf(
    you("a"),
    started,
    step("h", "other", "Inspect callers", { status: "done" }),
    said("m"),
    step("hr", "read", "src/session.rs", { status: "running", helper: "h" }),
  ).last!;
  const active = runningNow(withHelper);
  assert.equal(status(withHelper, calm, active?.steps[0], active?.isHelper, active?.steps.length ?? 0), "A helper is reading a file.");
});

test("inline status stays quiet without trailing periods and clears while thinking with a live thought", () => {
  const turns = turnsOf(...work);
  assert.equal(words(inlineStatusParts(turns.last!, calm)), "Thinking");
  assert.equal(words(inlineStatusParts(turns.last!, { ...calm, thought: "Checking the detail view" })), "");
  const runningCmd = { id: "c1", action: "run" as const, subject: "npm test", status: "running" as const };
  const editing = { id: "e1", action: "edit" as const, subject: "src/turn-view.ts", status: "running" as const };
  assert.equal(words(inlineStatusParts(turns.last!, { ...calm, thought: "Checking" }, runningCmd)), "Running a command");
  assert.equal(words(inlineStatusParts(turns.last!, calm, editing)), "Editing `turn-view.ts`");
  assert.equal(words(inlineStatusParts(turns.last!, calm, editing, false, 2)), "Editing a file");
  assert.equal(words(inlineStatusParts(turns.last!, calm, editing, true, 1)), "A helper is editing a file");
  turns.hear({ live: "text", message: "m", append: "It" }, MINUTE);
  assert.equal(words(inlineStatusParts(turns.last!, calm)), "Writing");
});

test("a turn that waits for you says that instead", () => {
  const asked: EventKind = { kind: "asked", id: "q", question: "Which?", choices: [], pick: null };
  assert.equal(status(turnsOf(you("a"), started, asked).last!, calm), "Waiting for your answer.");
});

const workedOf = (turn: Turn) => stretches(turn).map((stretch) => worked(stretch, turn, 0));
const madeOf = (turn: Turn) => made(turn).map(({ said }) => words(said));

test("folded work says how long it took", () => {
  const turns = new Turns();
  for (const event of log(you("a"), started, said("m"), finished)) turns.apply({ ...event, at_ms: 0 });
  assert.deepEqual(workedOf(turns.last!), ["Worked for less than 1s"]);
  assert.deepEqual(workedOf(turnsOf(...work, said("m"), finished).last!), ["Worked for 7m 00s"]);
});

test("under a reply is what changed, and the pull request with its status", () => {
  assert.deepEqual(madeOf(turnsOf(you("a"), started, said("m"), finished).last!), []);
  const pr: PullRequest = { number: 91, url: "https://x.test/91", state: "draft", checks: "passing", changes_requested: false, status: "draft" };
  const sub: EventKind = { kind: "subthread_started", thread: "t", title: "Write a test" };
  const over: EventKind = { kind: "subthread_finished", thread: "t", title: "Write a test", summary: "Wrote it.", end: "finished" };
  assert.deepEqual(madeOf(turnsOf(...work, sub, said("m"), finished).last!), ["2 files +10 −4"], "it's still in the conversation");
  const all = turnsOf(...work, sub, over, { kind: "pr_changed", pr, note: "" }, said("m"), finished).last!;
  assert.deepEqual(madeOf(all), ["2 files +10 −4", "#91, draft"]);
  assert.deepEqual(made(all).map(({ opens }) => opens), ["changes", "pr"]);
  const merged = turnsOf(you("a"), started, edit("1", "src/a.rs"), { kind: "pr_changed", pr: { ...pr, state: "merged", status: "merged" }, note: "" }, said("m"), finished).last!;
  assert.deepEqual(madeOf(merged), ["`a.rs` +5 −2", "#91, merged"]);

  const artifact = "/home/me/.meh/accounts/antigravity/.gemini/antigravity-cli/brain/s1/native_ui_kit_and_traces.md";
  const outsideOnly = turnsOf(
    you("a"), started, edit("1", "src/a.rs"), { kind: "pr_changed", pr, note: "" }, said("m"), finished,
    you("b"), started, edit("2", artifact), said("m2"), finished,
  ).last!;
  assert.deepEqual(made(outsideOnly), [
    { said: [{ code: "native_ui_kit_and_traces.md", title: artifact }, " ", { added: 5 }, " ", { removed: 2 }], opens: "file", path: artifact, about: artifact, verb: "Open file" },
  ]);

  const remembers = log(you("a"), started, edit("1", "src/a.rs"), edit("2", "MEMORY.md"), said("m"), finished);
  const inSummary = (inSpace: boolean) => made(reduced(remembers, inSpace).last!, "summary").map(({ said }) => words(said));
  assert.deepEqual(inSummary(true), ["`a.rs` +5 −2"], "Summary leaves out a Space's memory");
  assert.deepEqual(inSummary(false), ["2 files +10 −4"]);
  assert.deepEqual(madeOf(reduced(remembers, true).last!), ["2 files +10 −4"]);

  const mixed = turnsOf(you("a"), started, edit("1", "src/a.rs"), edit("2", artifact), said("m"), finished).last!;
  assert.deepEqual(made(mixed).map(({ opens, verb }) => [opens, verb]), [
    ["changes", "Open changes"],
    ["file", "Open file"],
  ]);
});

test("a subthread's time is in minutes, or seconds once it's done", () => {
  assert.deepEqual([40_000, 4.5 * MINUTE].map(running), ["", "4m"]);
  assert.deepEqual([null, 40_000, 72 * MINUTE].map(took), ["", "40s", "1h 12m"]);
});

test("what it told another thread is quoted, up to a line", () => {
  assert.equal(quoted("\nUse the .deb.\n\nIt has the updater."), "“Use the .deb.”");
  const long = quoted("word ".repeat(60));
  assert.ok(long.endsWith("word…”") && long.length < 125, long);
});

test("what it waits for hides default deadlines and formats timers and links", () => {
  const c18 = clock(at(18, 0));
  const item = (more: Partial<Parameters<typeof waitingLine>[0]> = {}): Parameters<typeof waitingLine>[0] => ({
    ids: ["w"],
    kind: "pr",
    label: "Checks on #482",
    text: "checks on #482",
    at_ms: at(18, 0),
    show_time: false,
    is_timer: false,
    ...more,
  });
  assert.deepEqual(waitingLine(item(), today), { before: "Waiting for checks on #482.", link: null, after: "" });
  assert.equal(waitingTooltip(item(), today), `Until ${c18}`);
  assert.equal(waitingTime(item(), today), "");

  const explicit = item({ show_time: true, target: { is: "url", url: "https://github.com/a/b/pull/482" } });
  assert.deepEqual(waitingLine(explicit, today), { before: "Waiting for ", link: "checks on #482", after: `, until ${c18}.` });
  assert.equal(waitingTooltip(explicit, today), "");
  assert.equal(waitingTime(explicit, today), `until ${c18}`);

  const thread = item({ kind: "thread", label: "Fix release", text: '"Fix release"', target: { is: "thread", thread: "t1" } });
  assert.deepEqual(waitingLine(thread, today), { before: 'Waiting for "', link: "Fix release", after: '".' });

  const timer = item({ kind: "timer", label: "Apple to notarize", text: "Apple to notarize", show_time: true, is_timer: true });
  assert.deepEqual(waitingLine(timer, today), { before: `At ${c18}: Apple to notarize.`, link: null, after: "" });
  assert.equal(waitingTime(timer, today), c18);

  const plainTimer = item({ kind: "timer", label: "Timer", text: "", show_time: true, is_timer: true });
  assert.deepEqual(waitingLine(plainTimer, today), { before: `Carries on at ${c18}.`, link: null, after: "" });

  const later = item({ kind: "timer", label: "Look again", text: "Look again", at_ms: undefined, show_time: false, is_timer: true });
  assert.deepEqual(waitingLine(later, today), { before: "Carries on later: Look again.", link: null, after: "" });

  assert.equal(waitingSummary(4), "Waiting on 4 things");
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
  const c1338 = clock(at(13, 38));
  const c1430 = clock(at(14, 30));
  assert.equal(paused(pause, "Work Claude", today), `Work Claude hit its 5-hour limit, so the thread paused at ${c1338}. It'll pick up on its own at ${c1430}.`);
  assert.equal(paused({ ...pause, over: true }, "Work Claude", today), `Work Claude hit its 5-hour limit, so the thread paused at ${c1338}.`, "it was archived");
  const tries = { ...pause, window: "", tries: true };
  assert.equal(paused(tries, "Codex", today), `Codex hit its limit, so the thread paused at ${c1338}. OpenAI doesn't say when it resets, so meh tries again at ${c1430}, or when you send something.`);
  assert.equal(paused({ ...tries, auto: false }, "Codex", today), `Codex hit its limit, so the thread paused at ${c1338}. It won't pick up until you send something.`);
  assert.equal(paused({ ...pause, auto: false }, "Work Claude", today), `Work Claude hit its 5-hour limit, so the thread paused at ${c1338}. It won't pick up until you send something.`);
});

test("a turn that was cut off says by what, and that it picks up", () => {
  const pause = { window: "", until: 0, auto: true, cutOff: "meh", resumed: null, over: false, at: at(13, 38) } as const;
  const c1338 = clock(at(13, 38));
  const c1339 = clock(at(13, 39));
  assert.equal(paused(pause, "Work Claude", today), `meh restarted while this was running, at ${c1338}. It'll pick up on its own.`);
  assert.equal(paused({ ...pause, auto: false }, "Work Claude", today), `meh restarted while this was running, at ${c1338}. It won't pick up until you send something.`);
  assert.equal(paused({ ...pause, cutOff: "agent", resumed: at(13, 39), over: true }, "Work Claude", today), `The agent stopped unexpectedly at ${c1338}. It picked up again at ${c1339}.`);
});

test("a dead sign-in says what to do, and later that it's over", () => {
  const signIn = "Sign in to Claude on linux-02 again";
  const pause = { window: "", until: 0, auto: false, signIn, resumed: null, over: false, at: at(13, 38) };
  const c1350 = clock(at(13, 50));
  assert.equal(paused(pause, "Work Claude", today), `${signIn}, and it carries on.`);
  assert.equal(paused({ ...pause, resumed: at(13, 50), over: true }, "Work Claude", today), `Work Claude's sign-in stopped working. It picked up again at ${c1350}.`);
});

test("only a pull request that's open can need fixing", () => {
  const pr: PullRequest = { number: 482, url: "https://x.test/1", state: "open", checks: "failing", changes_requested: false, status: "checks_fail" };
  assert.equal(needsFix(pr), true);
  assert.equal(needsFix({ status: "merged" }), false);
});

test("what a command printed reads as in the side panel", () => {
  for (const [printed, now, says] of prints) assert.deepEqual([latest(printed, now), lastOutput(printed, now)], says);
});

test("a pull request looks and reads as in the apps", () => {
  for (const [pr, { icon, tone, says }] of pulls) {
    assert.deepEqual([prIconOf(pr), PR[pr.status].tone, pullRequest(pr)], [icon, tone, `${says}.`]);
  }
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

test("only what sets a goal is shown as one", () => {
  for (const text of ["/goal All tests pass", "/goal clear the backlog", "/goal stop the leak", "/goal  resumes"]) assert.ok(setsGoal(text), text);
  for (const text of ["/goal", "/goal clear", "/goal Clear", "/goal stop", "/goal pause", "/goal  resume\n", "clear"]) assert.ok(!setsGoal(text), text);
});

test("blocked worker says blocked and unblock", () => {
  const said = whyNotGoing({ name: "gpu-01", why: "suspended", since_ms: null }, null, [], today);
  assert.deepEqual(said, {
    who: "gpu-01",
    what: "gpu-01 is blocked",
    next: "What you send goes out once you unblock it.",
  });
});
