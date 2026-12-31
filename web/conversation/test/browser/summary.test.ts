import assert from "node:assert/strict";
import { test } from "node:test";
import { many } from "../../dev/script.ts";
import type { Event, EventKind, Platform } from "../../src/proto.ts";
import type { Tab } from "./chrome.ts";
import { NOW, frame, hostForTests } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

const LONG_ANALYSIS =
  "Here is the complete diagnosis of the race condition across concurrent token refreshes, including why serializing the refresh loop avoids duplicate invalidations without adding latency.";

function makeEvents(startSeq: number, kinds: EventKind[]): Event[] {
  return kinds.map((kind, i) => ({ seq: startSeq + i, at_ms: NOW + (startSeq + i) * 60_000, ...kind }));
}

function summaryTurn(startSeq: number, outlined: boolean): Event[] {
  const user: EventKind = { kind: "user_message", id: `u-${startSeq}`, content: [{ type: "text", text: "Fix the race" }], device: "d1", queued: false };
  const started: EventKind = { kind: "turn_started" };
  const narration: EventKind = { kind: "agent_message", id: `m1-${startSeq}`, content: [{ type: "text", text: "Inspecting auth.rs now." }] };
  const step1: EventKind = { kind: "step", id: `s1-${startSeq}`, action: "read", subject: "auth.rs", status: "done" };
  const analysis: EventKind = { kind: "agent_message", id: `m2-${startSeq}`, content: [{ type: "text", text: LONG_ANALYSIS }] };
  const step2: EventKind = {
    kind: "step",
    id: `s2-${startSeq}`,
    action: "edit",
    subject: "MEMORY.md",
    status: "done",
    files: [{ path: "MEMORY.md", added: 5, removed: 1 }],
  };
  const mem: EventKind = { kind: "memory_changed", content_hash: "abc" };
  const shortClose: EventKind = { kind: "agent_message", id: `m3-${startSeq}`, content: [{ type: "text", text: "Done!" }] };
  const done: EventKind = { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } };
  if (!outlined) return makeEvents(startSeq, [user, started, narration, step1, analysis, step2, mem, shortClose, done]);
  return [
    { seq: startSeq, at_ms: NOW + startSeq * 60_000, ...user },
    { seq: startSeq + 1, at_ms: NOW + (startSeq + 1) * 60_000, ...started },
    { seq: startSeq + 2, at_ms: NOW + (startSeq + 2) * 60_000, ...narration },
    { seq: startSeq + 3, at_ms: NOW + (startSeq + 3) * 60_000, kind: "skipped", last: startSeq + 3, steps: 1, failed: 0 },
    { seq: startSeq + 4, at_ms: NOW + (startSeq + 4) * 60_000, ...analysis },
    { seq: startSeq + 5, at_ms: NOW + (startSeq + 5) * 60_000, kind: "skipped", last: startSeq + 5, steps: 1, failed: 0, files: [{ path: "MEMORY.md", added: 5, removed: 1 }] },
    { seq: startSeq + 6, at_ms: NOW + (startSeq + 6) * 60_000, ...mem },
    { seq: startSeq + 7, at_ms: NOW + (startSeq + 7) * 60_000, ...shortClose },
    { seq: startSeq + 8, at_ms: NOW + (startSeq + 8) * 60_000, ...done },
  ];
}

async function openInSummary(events: Event[], options: { height?: number; platform?: Platform } = {}) {
  const { tab, scene } = await host.open("long", {
    height: options.height ?? 900,
    ticks: true,
    platform: options.platform ?? "desktop",
    edit: (s) => {
      s.events = events;
      s.summary = { ...s.summary, seq: events.at(-1)!.seq, in_space: true };
    },
  });
  await tab.run(`meh.hear({ tell: "viewMode", view: "summary" }); ${frame}`);
  return { tab, scene };
}

const visibleProse = (tab: Tab) =>
  tab.run<string[]>(`return [...document.querySelectorAll(".log .agent")].map((node) => node.innerText.trim())`);

test("summary mode keeps one row for the work and hides a Space's memory, notes, and subthread cards, and restores them in transcript", async () => {
  const whole = summaryTurn(1, false);
  const short = summaryTurn(1, true);

  const { tab: wholeTab } = await openInSummary(whole);
  const wholeProse = await visibleProse(wholeTab);
  assert.deepEqual(wholeProse, [LONG_ANALYSIS, "Done!"]);
  assert.equal(await wholeTab.run<number>(`return document.querySelectorAll(".log .fold").length`), 1);
  assert.equal(await wholeTab.run<number>(`return document.querySelectorAll(".log .made").length`), 0);
  assert.deepEqual(wholeTab.errors, []);

  const { tab: shortTab } = await openInSummary(short);
  assert.deepEqual(await visibleProse(shortTab), wholeProse);
  assert.equal(await shortTab.run<number>(`return document.querySelectorAll(".log .fold").length`), 1);
  assert.equal(await shortTab.run<number>(`return document.querySelectorAll(".log .made").length`), 0);
  assert.deepEqual(shortTab.errors, []);

  const spaceTimeline = makeEvents(1, [
    { kind: "user_message", id: "u1", content: [{ type: "text", text: "Kick off the check" }], device: "d1", queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "s1", action: "other", subject: "thread_start", status: "done" },
    { kind: "agent_message", id: "m1", content: [{ type: "text", text: "Started the check subthread." }] },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
    { kind: "subthread_finished", thread: "sub-1", title: "Run checks", summary: "All green.", end: "finished" },
    { kind: "user_message", id: "sub-msg", content: [{ type: "text", text: 'From the thread "Run checks", not the person:\n\nChecks passed.' }], device: null, from: { thread: "sub-1", title: "Run checks" }, queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "s2", action: "edit", subject: "MEMORY.md", status: "done", files: [{ path: "MEMORY.md", added: 3, removed: 0 }] },
    { kind: "agent_message", id: "m2", content: [{ type: "text", text: "All checks passed." }] },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
    { kind: "memory_changed", content_hash: "mem1" },
    { kind: "user_message", id: "u2", content: [{ type: "text", text: "Great!" }], device: "d1", queued: false },
    { kind: "turn_started" },
    { kind: "agent_message", id: "m3", content: [{ type: "text", text: "Let me know what's next." }] },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
  ]);
  const { tab: spaceTab } = await openInSummary(spaceTimeline);
  assert.equal(await spaceTab.run<number>(`return document.querySelectorAll(".log .fold").length`), 2);
  assert.equal(await spaceTab.run<number>(`return document.querySelectorAll(".log .made").length`), 0);
  assert.equal(await spaceTab.run<number>(`return document.querySelectorAll(".log .theirs").length`), 0);
  assert.equal(await spaceTab.run<number>(`return document.querySelectorAll(".log .subthreads").length`), 0);
  assert.doesNotMatch(await spaceTab.run<string>(`return document.querySelector(".log").innerText`), /Memory updated/);
  assert.deepEqual(await visibleProse(spaceTab), ["Started the check subthread.", "All checks passed.", "Let me know what's next."]);

  await spaceTab.run(`meh.hear({ tell: "viewMode", view: "transcript" }); ${frame}`);
  assert.ok((await spaceTab.run<number>(`return document.querySelectorAll(".log .fold").length`)) >= 2);
  assert.equal(await spaceTab.run<number>(`return document.querySelectorAll(".log .made").length`), 1);
  assert.equal(await spaceTab.run<number>(`return document.querySelectorAll(".log .theirs").length`), 1);
  assert.match(await spaceTab.run<string>(`return document.querySelector(".log").innerText`), /Memory updated/);
  assert.deepEqual(spaceTab.errors, []);
});

test("loading older turns while reading inside a revealed fold in summary mode does not jump scroll position", async () => {
  const older = many(16, NOW).events;
  const start = older.length + 1;
  const tail = [
    ...summaryTurn(start, false),
    ...summaryTurn(start + 9, false),
  ];
  const { tab } = await openInSummary(tail, { height: 320 });
  await tab.run(`meh.hear({ tell: "find", seq: ${start + 2}, words: ["Inspecting"] }); ${frame}`);
  await tab.run(`
    const item = document.querySelector('[data-key="m1-${start}"]');
    const box = document.querySelector(".scroll");
    box.scrollTop += item.getBoundingClientRect().top - box.getBoundingClientRect().top - 40;
    ${atRest}
  `);
  const before = await tab.run<number>(`return document.querySelector('[data-key="m1-${start}"]').getBoundingClientRect().top`);
  const beforeHeight = await tab.run<number>(`return document.querySelector(".scroll").scrollHeight`);
  await tab.run(`meh.hear({ tell: "older", events: ${JSON.stringify(older)} }); ${frame}`);
  const after = await tab.run<number>(`return document.querySelector('[data-key="m1-${start}"]').getBoundingClientRect().top`);
  const afterHeight = await tab.run<number>(`return document.querySelector(".scroll").scrollHeight`);
  assert.ok(afterHeight > beforeHeight + 500, "older turns were prepended");
  assert.ok(Math.abs(after - before) < 1.5, `expected no scroll jump, got ${before} -> ${after}`);
  assert.deepEqual(tab.errors, []);
});

test("earlier failure stays visible after a later success in summary mode", async () => {
  const events = makeEvents(1, [
    { kind: "user_message", id: "u1", content: [{ type: "text", text: "Deploy" }], device: "d1", queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "s1", action: "run", subject: "deploy", status: "failed" },
    { kind: "turn_finished", outcome: "failed", error: "Connection refused", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
    { kind: "user_message", id: "u2", content: [{ type: "text", text: "Retry" }], device: "d1", queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "s2", action: "run", subject: "deploy", status: "done" },
    { kind: "agent_message", id: "m2", content: [{ type: "text", text: "Deployed." }] },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
  ]);
  const { tab } = await openInSummary(events);
  const text = await tab.run<string>(`return document.querySelector(".log").innerText`);
  assert.match(text, /Connection refused/);
  assert.match(text, /Deployed\./);
  assert.deepEqual(tab.errors, []);
});

test("outside a Space, a turn with nothing for you keeps a row for the result that woke it", async () => {
  const usage = { input: 0, output: 0, cache_read: 0, cache_write: 0 };
  const events = makeEvents(1, [
    { kind: "user_message", id: "u1", content: [{ type: "text", text: "Fix the export" }], device: "d1", queued: false },
    { kind: "turn_started" },
    { kind: "agent_message", id: "m1", content: [{ type: "text", text: "Started it." }] },
    { kind: "turn_finished", outcome: "finished", usage },
    { kind: "subthread_finished", thread: "t1", title: "Find the lock", summary: "Found it.", end: "finished" },
    { kind: "turn_started" },
    { kind: "step", id: "s1", action: "read", subject: "lock.rs", status: "done" },
    { kind: "turn_finished", outcome: "finished", nothing_for_you: true, usage },
  ]);
  const { tab } = await host.open("long", { edit: (s) => {
    s.events = events;
    s.summary = { ...s.summary, seq: events.at(-1)!.seq };
  } });
  await tab.run(`meh.hear({ tell: "viewMode", view: "summary" }); ${frame}`);
  assert.doesNotMatch(await tab.run<string>(`return document.querySelector(".log").innerText`), /Find the lock/);
  await tab.run(`document.querySelector(".fold > button").click(); ${frame}`);
  assert.match(await tab.run<string>(`return document.querySelector(".log").innerText`), /Find the lock/);
  assert.deepEqual(tab.errors, []);
});

test("a running turn says what it does below what another thread wrote to it", async () => {
  const events = makeEvents(1, [
    { kind: "user_message", id: "u1", content: [{ type: "text", text: "Check logs" }], device: "d1", queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "s1", action: "run", subject: "check", status: "running" },
    { kind: "user_message", id: "t1", content: [{ type: "text", text: "The CSV is done." }], device: null, from: { thread: "sub-1", title: "Export" }, queued: false },
  ]);
  const { tab } = await host.open("long", { edit: (s) => {
    s.events = events;
    s.summary = { ...s.summary, seq: events.at(-1)!.seq };
  } });
  await tab.run(`meh.hear({ tell: "viewMode", view: "summary" }); ${frame}`);
  assert.ok(await tab.run<boolean>(`return document.querySelector(".now-status").getBoundingClientRect().top > document.querySelector(".log .theirs").getBoundingClientRect().top`));
  assert.equal(await tab.run<number>(`return document.querySelectorAll(".fold-status:not([hidden])").length`), 0);
  assert.deepEqual(tab.errors, []);
});

test("a running turn says what it does and thinks below its last message in both views", async () => {
  const events = makeEvents(1, [
    { kind: "user_message", id: "u1", content: [{ type: "text", text: "Check logs" }], device: "d1", queued: false },
    { kind: "turn_started" },
    ...Array.from({ length: 14 }, (_, i): EventKind[] => [
      { kind: "agent_message", id: `m${i}`, content: [{ type: "text", text: `Part ${i + 1} is clean, so I'm going on with the next one.` }] },
      { kind: "step", id: `s${i}`, action: "run", subject: `check ${i + 1}`, status: i === 13 ? "running" : "done" },
    ]).flat(),
  ]);
  const { tab } = await openInSummary(events, { height: 600 });
  await tab.run(`const box = document.querySelector(".scroll"); box.scrollTop = box.scrollHeight; ${frame} ${frame}`);
  const seen = () => tab.run<{ status: string; isBelow: boolean; isInSight: boolean; inRow: string }>(`
    const status = document.querySelector(".now-status");
    const box = status?.getBoundingClientRect();
    return {
      status: status?.textContent ?? "",
      isBelow: !!box && box.top > [...document.querySelectorAll(".log .agent")].at(-1).getBoundingClientRect().top,
      isInSight: !!box && box.top >= 0 && box.bottom <= innerHeight,
      inRow: [...document.querySelectorAll(".fold-status:not([hidden])")].map((node) => node.textContent).join(),
    };
  `);
  const now = await seen();
  assert.match(now.status, /check 14|command/);
  assert.deepEqual([now.isBelow, now.isInSight, now.inRow], [true, true, ""]);

  const thinking = makeEvents(1, [
    { kind: "user_message", id: "u1", content: [{ type: "text", text: "Check logs" }], device: "d1", queued: false },
    { kind: "turn_started" },
  ]);
  const { tab: thinkingTab } = await openInSummary(thinking);
  const itsThought = () => thinkingTab.run<string>(`return document.querySelector(".now-thought-text")?.textContent ?? ""`);
  await thinkingTab.run(`meh.hear({ tell: "live", live: { live: "thinking", summary: "Analyzing stack trace" } }); ${frame}`);
  assert.equal(await itsThought(), "Analyzing stack trace");
  await thinkingTab.run(`meh.hear({ tell: "viewMode", view: "transcript" }); ${frame}`);
  assert.equal(await itsThought(), "Analyzing stack trace");
  assert.deepEqual([...tab.errors, ...thinkingTab.errors], []);
});

test("toggling summary and transcript restores reading position cleanly even with an open question", async () => {
  const base = many(12, NOW).events;
  const lastSeq = base.at(-1)!.seq;
  const events: Event[] = [
    ...base,
    {
      seq: lastSeq + 1,
      at_ms: NOW + (lastSeq + 1) * 60_000,
      kind: "asked",
      id: "q-open",
      question: "Should I ship this?",
      choices: ["Yes", "No"],
      pick: 0,
    },
  ];
  const { tab } = await openInSummary(events, { height: 350 });
  const target = base.find((e) => e.kind === "user_message" && e.seq > 10)!;
  assert.ok(target && target.kind === "user_message");

  await tab.run(`
    const box = document.querySelector(".scroll");
    box.scrollTop = 0;
    ${frame}
    const node = document.querySelector('[data-key="${target.id}"]');
    box.scrollTop += node.getBoundingClientRect().top - box.getBoundingClientRect().top - 8;
    ${atRest}
  `);
  const before = await tab.run<number>(`return document.querySelector('[data-key="${target.id}"]').getBoundingClientRect().top`);
  await tab.run(`meh.hear({ tell: "viewMode", view: "transcript" }); ${frame}`);
  const inTranscript = await tab.run<number>(`return document.querySelector('[data-key="${target.id}"]').getBoundingClientRect().top`);
  assert.ok(Math.abs(inTranscript - before) < 2, `transcript toggle jumped: ${before} -> ${inTranscript}`);

  await tab.run(`meh.hear({ tell: "viewMode", view: "summary" }); ${frame}`);
  const backInSummary = await tab.run<number>(`return document.querySelector('[data-key="${target.id}"]').getBoundingClientRect().top`);
  assert.ok(Math.abs(backInSummary - before) < 2, `summary toggle jumped: ${before} -> ${backInSummary}`);
  assert.deepEqual(tab.errors, []);
});

test("on mobile, toggling view mode during touch waits until still and restores reading position", async () => {
  const events = many(12, NOW).events;
  const { tab } = await openInSummary(events, { height: 350, platform: "mobile" });
  const target = events.find((e) => e.kind === "user_message" && e.seq > 10)!;
  assert.ok(target && target.kind === "user_message");

  await tab.run(`
    const box = document.querySelector(".scroll");
    box.scrollTop = 0;
    ${frame}
    const node = document.querySelector('[data-key="${target.id}"]');
    box.scrollTop += node.getBoundingClientRect().top - box.getBoundingClientRect().top - 8;
    ${atRest}
  `);
  const before = await tab.run<number>(`return document.querySelector('[data-key="${target.id}"]').getBoundingClientRect().top`);
  await tab.run(`
    window.touched = document.querySelector('[data-key="${target.id}"]');
    touched.dispatchEvent(new TouchEvent("touchstart", { bubbles: true }));
    meh.hear({ tell: "viewMode", view: "transcript" });
    ${frame}
  `);
  assert.equal(await tab.run<string>(`return document.documentElement.dataset.view`), "summary", "view does not mutate mid-touch");
  await tab.run(`touched.dispatchEvent(new TouchEvent("touchend", { bubbles: true })); ${atRest} ${frame}`);
  assert.equal(await tab.run<string>(`return document.documentElement.dataset.view`), "transcript");
  const after = await tab.run<number>(`return document.querySelector('[data-key="${target.id}"]').getBoundingClientRect().top`);
  assert.ok(Math.abs(after - before) < 2, `mobile toggle jumped: ${before} -> ${after}`);
  assert.deepEqual(tab.errors, []);
});

test("revealed summary fold indents work after the promoted answer and collapses cleanly without orphaning items", async () => {
  const events = summaryTurn(1, false);
  const { tab } = await openInSummary(events);
  await tab.run(`meh.hear({ tell: "find", seq: 7, words: ["Memory"] }); ${frame}`);
  const memInside = await tab.run<boolean>(`
    const mem = [...document.querySelectorAll(".log .line")].find((node) => node.textContent.includes("Memory updated"));
    return !!mem?.classList.contains("inside");
  `);
  assert.equal(memInside, true, "trailing folded work after the promoted answer stays indented under the fold");
  await tab.run(`document.querySelector(".fold > button").click(); ${frame}`);
  assert.equal(await tab.run<number>(`return document.querySelectorAll(".log .fold").length`), 1);
  assert.doesNotMatch(await tab.run<string>(`return document.querySelector(".log").innerText`), /Memory updated/);
  assert.deepEqual(tab.errors, []);
});

test("summary mode preserves transcript spacing across empty turns, cards, PR chips, and bottom boxes", async () => {
  const activeSub = {
    "sub-active": {
      title: "Restrict ambient_reply to full-screen tabs",
      state: "working" as const,
      began_ms: NOW - 69 * 60_000,
      is_working: true,
      is_away: false,
      asks: null,
      project: null,
      profile: null,
      device: null,
      pr: null,
    },
  };
  const oneWait = [{ ids: ["w1"], kind: "timer" as const, label: "5m timer", text: "Waiting 5 minutes.", at_ms: NOW + 300_000, show_time: true, is_timer: true }];
  const onePerm = [{ id: "p1", stage: "waiting" as const, title: "Allow bash?", says: "Run tests", trouble: null, whereToAnswer: null, canReview: true, canDecline: true, targetArtifact: null }];
  const oneFinding = [{ id: "f1", automationId: "a1", automationName: "Nightly check", summary: "Found 1 flaky test", statusLabel: "Done", atMs: NOW, threadId: "t-run", isError: false, isPaused: false, canDismiss: true, canManage: true }];

  const gapBetween = (tab: Tab, fromSelector: string, toSelector: string) =>
    tab.run<number>(`
      const from = document.querySelector(${JSON.stringify(fromSelector)});
      const to = document.querySelector(${JSON.stringify(toSelector)});
      const fromBox = (from.matches(".you, .agent, .theirs") ? from.querySelector(".what") : from).getBoundingClientRect();
      const toBox = (to.matches(".you, .agent, .theirs") ? to.querySelector(".what") : to).getBoundingClientRect();
      return Math.round((toBox.top - fromBox.bottom) * 10) / 10;
    `);

  const timeline = makeEvents(1, [
    { kind: "user_message", id: "u1", content: [{ type: "text", text: "Kick off checks." }], device: "d1", queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "s1", action: "edit", subject: "MEMORY.md", status: "done", files: [{ path: "MEMORY.md", added: 2, removed: 0 }] },
    { kind: "agent_message", id: "m1", content: [{ type: "text", text: "First reply." }] },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
    { kind: "memory_changed", content_hash: "mem1" },
    { kind: "user_message", id: "sub-quiet", content: [{ type: "text", text: "Quiet check-in" }], device: null, from: { thread: "t1", title: "Sub 1" }, queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "s2", action: "read", subject: "MEMORY.md", status: "done" },
    { kind: "agent_message", id: "m-quiet", content: [{ type: "text", text: "Nothing to report." }] },
    { kind: "turn_finished", outcome: "finished", nothing_for_you: true, usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
    { kind: "user_message", id: "sub-work", content: [{ type: "text", text: "Silent update" }], device: null, from: { thread: "t2", title: "Sub 2" }, queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "s3", action: "read", subject: "a.rs", status: "done" },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
    { kind: "user_message", id: "u2", content: [{ type: "text", text: "Set up a new space." }], device: "d1", queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "s4", action: "edit", subject: "MEMORY.md", status: "done", files: [{ path: "MEMORY.md", added: 3, removed: 0 }] },
    { kind: "agent_message", id: "m2", content: [{ type: "text", text: "Sounds good—dedicated Space makes total sense." }] },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
    { kind: "memory_changed", content_hash: "mem2" },
    { kind: "user_message", id: "sub-proactive", content: [{ type: "text", text: "Checks finished" }], device: null, from: { thread: "t3", title: "Sub 3" }, queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "s5", action: "read", subject: "report.csv", status: "done" },
    { kind: "agent_message", id: "m3", content: [{ type: "text", text: "All checks passed." }] },
    { kind: "shown", content: [{ type: "resource", uri: "file:///report.csv", mime: "text/csv", data: { base64: "YSxiCjEsMg==" } }], by: "show" },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
    { kind: "memory_changed", content_hash: "mem3" },
  ]);

  const { tab: summaryTab } = await host.open("long", {
    height: 1200,
    ticks: true,
    edit: (s) => {
      s.events = timeline;
      s.summary = { ...s.summary, seq: timeline.at(-1)!.seq, in_space: true };
      s.subthreads = activeSub;
    },
  });
  await summaryTab.run(`meh.hear({ tell: "viewMode", view: "summary" }); ${frame}`);

  const rows = await summaryTab.run<number>(`return [...document.querySelectorAll(".log .fold")].map((fold, i) => (fold.id = "row" + i)).length`);
  assert.equal(rows, 4, "the turns that had nothing to say have no row");
  assert.equal(await gapBetween(summaryTab, '[data-key="u1"]', "#row0"), 24, ".you -> the row above the answer stays 24px");
  assert.equal(await gapBetween(summaryTab, '[data-key="m1"]', "#row1"), 24, ".agent -> the next turn's row across 2 empty turns stays 24px");
  assert.equal(await gapBetween(summaryTab, '[data-key="u2"]', "#row2"), 24, ".you -> the row above the answer stays 24px");
  assert.equal(await gapBetween(summaryTab, '[data-key="m2"]', "#row3"), 24, ".agent -> the next turn's row across an empty turn stays 24px");
  assert.equal(await gapBetween(summaryTab, '[data-key="m3"]', ".log .entry.boxed"), 10, ".agent -> CardView stays 10px");
  assert.equal(await gapBetween(summaryTab, ".log .entry.boxed .card", ".going"), 14, "last visible entry -> GoingBox keeps 14px despite trailing empty turn");

  const emptyHeights = await summaryTab.run<number[]>(`
    return [...document.querySelectorAll(".log > .turn[data-empty]")].map((t) => t.getBoundingClientRect().height);
  `);
  assert.deepEqual(emptyHeights, [0, 0, 0, 0]);
  assert.deepEqual(summaryTab.errors, []);

  const replyWithTrailingMem = makeEvents(1, [
    { kind: "user_message", id: "u1", content: [{ type: "text", text: "I'll set up a new space." }], device: "d1", queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "s1", action: "edit", subject: "MEMORY.md", status: "done", files: [{ path: "MEMORY.md", added: 2, removed: 0 }] },
    { kind: "agent_message", id: "m1", content: [{ type: "text", text: "Sounds good—a dedicated Space makes total sense." }] },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
    { kind: "memory_changed", content_hash: "mem1" },
  ]);

  const { tab: goingTab } = await host.open("long", {
    height: 800,
    ticks: true,
    edit: (s) => {
      s.events = replyWithTrailingMem;
      s.summary = { ...s.summary, seq: replyWithTrailingMem.at(-1)!.seq, in_space: true };
      s.subthreads = activeSub;
    },
  });
  await goingTab.run(`meh.hear({ tell: "viewMode", view: "summary" }); ${frame}`);
  assert.equal(await gapBetween(goingTab, '[data-key="u1"]', ".log .fold"), 24);
  assert.equal(await gapBetween(goingTab, '[data-key="m1"]', ".going"), 14, ".agent -> GoingBox keeps 14px with trailing orphan memory_changed");
  assert.deepEqual(goingTab.errors, []);

  const { tab: waitsTab } = await host.open("long", {
    height: 800,
    ticks: true,
    edit: (s) => {
      s.events = replyWithTrailingMem;
      s.summary = { ...s.summary, seq: replyWithTrailingMem.at(-1)!.seq, in_space: true, waiting: oneWait };
    },
  });
  await waitsTab.run(`meh.hear({ tell: "viewMode", view: "summary" }); ${frame}`);
  assert.equal(await gapBetween(waitsTab, '[data-key="m1"]', ".waits"), 14, ".agent -> Waits keeps 14px with trailing empty turn");
  assert.deepEqual(waitsTab.errors, []);

  const { tab: permsTab } = await host.open("long", {
    height: 800,
    ticks: true,
    edit: (s) => {
      s.events = replyWithTrailingMem;
      s.summary = { ...s.summary, seq: replyWithTrailingMem.at(-1)!.seq, in_space: true };
      s.permissions = onePerm;
    },
  });
  await permsTab.run(`meh.hear({ tell: "viewMode", view: "summary" }); ${frame}`);
  assert.equal(await gapBetween(permsTab, '[data-key="m1"]', ".permissions"), 18, ".agent -> Permissions keeps 18px with trailing empty turn");
  assert.deepEqual(permsTab.errors, []);

  const { tab: findingsTab } = await host.open("long", {
    height: 800,
    ticks: true,
    edit: (s) => {
      s.events = replyWithTrailingMem;
      s.summary = { ...s.summary, seq: replyWithTrailingMem.at(-1)!.seq, in_space: true };
      s.automationFindings = oneFinding;
    },
  });
  await findingsTab.run(`meh.hear({ tell: "viewMode", view: "summary" }); ${frame}`);
  assert.equal(await gapBetween(findingsTab, '[data-key="m1"]', ".automation-findings"), 14, ".agent -> AutomationFindings keeps 14px with trailing empty turn");
  assert.deepEqual(findingsTab.errors, []);

  const { tab: bareTab } = await openInSummary(replyWithTrailingMem);
  assert.equal(await bareTab.run<string>(`return getComputedStyle(document.querySelector('[data-key="m1"]')).paddingBottom`), "0px");
  assert.deepEqual(bareTab.errors, []);

  const prOnlyTurn = makeEvents(1, [
    { kind: "user_message", id: "u1", content: [{ type: "text", text: "Open the PR" }], device: "d1", queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "s1", action: "edit", subject: "a.rs", status: "done", files: [{ path: "a.rs", added: 3, removed: 1 }] },
    { kind: "pr_changed", pr: { number: 42, url: "https://github.com/dcramer/meh/pull/42", state: "open", checks: "passing", changes_requested: false, status: "ready" }, note: "" },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
  ]);
  const { tab: prTab } = await openInSummary(prOnlyTurn);
  assert.equal(await gapBetween(prTab, '[data-key="u1"]', ".log .fold"), 24, ".you -> the row of a turn without prose keeps 24px");
  assert.deepEqual(prTab.errors, []);

  const runningTurn = makeEvents(1, [
    { kind: "user_message", id: "u1", content: [{ type: "text", text: "Run tests" }], device: "d1", queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "s1", action: "run", subject: "cargo test", status: "running" },
  ]);
  const { tab: runningTab } = await openInSummary(runningTurn);
  assert.equal(await gapBetween(runningTab, '[data-key="u1"]', ".log .entry.fold"), 24, ".you -> live running fold stays 24px");
  assert.deepEqual(runningTab.errors, []);

  const proactiveRunning = makeEvents(1, [
    { kind: "user_message", id: "u1", content: [{ type: "text", text: "Start" }], device: "d1", queued: false },
    { kind: "turn_started" },
    { kind: "agent_message", id: "m1", content: [{ type: "text", text: "Started." }] },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
    { kind: "memory_changed", content_hash: "mem1" },
    { kind: "user_message", id: "sub1", content: [{ type: "text", text: "Update from sub" }], device: null, from: { thread: "t1", title: "Sub 1" }, queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "s2", action: "run", subject: "cargo test", status: "running" },
  ]);
  const { tab: proactiveRunTab } = await openInSummary(proactiveRunning);
  assert.equal(await gapBetween(proactiveRunTab, '[data-key="m1"]', ".log .entry.fold"), 24, ".agent -> proactive running fold keeps 24px");
  assert.deepEqual(proactiveRunTab.errors, []);

  const proactiveFailed = makeEvents(1, [
    { kind: "user_message", id: "u1", content: [{ type: "text", text: "Start" }], device: "d1", queued: false },
    { kind: "turn_started" },
    { kind: "agent_message", id: "m1", content: [{ type: "text", text: "Started." }] },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
    { kind: "user_message", id: "sub1", content: [{ type: "text", text: "Update from sub" }], device: null, from: { thread: "t1", title: "Sub 1" }, queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "s2", action: "run", subject: "deploy", status: "failed" },
    { kind: "turn_finished", outcome: "failed", error: "Connection refused", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
  ]);
  const { tab: proactiveFailTab } = await openInSummary(proactiveFailed);
  assert.equal(await gapBetween(proactiveFailTab, '[data-key="m1"]', ".log .fold"), 24, ".agent -> the row of a turn that failed keeps 24px");
  assert.deepEqual(proactiveFailTab.errors, []);
});

test("revealed fold on a quiet turn survives scroll-away and resize without disappearing, and mode toggle clears stale fold keys", async () => {
  const kinds: EventKind[] = [
    { kind: "user_message", id: "u0", content: [{ type: "text", text: "Kick off" }], device: "d1", queued: false },
    { kind: "turn_started" },
    { kind: "agent_message", id: "m0", content: [{ type: "text", text: "Started." }] },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
    { kind: "user_message", id: "sub-quiet", content: [{ type: "text", text: "Quiet check-in" }], device: null, from: { thread: "t1", title: "Sub 1" }, queued: false },
    { kind: "turn_started" },
    { kind: "step", id: "sq", action: "read", subject: "MEMORY.md", status: "done" },
    { kind: "agent_message", id: "mq", content: [{ type: "text", text: "Unique quiet marker." }] },
    { kind: "turn_finished", outcome: "finished", nothing_for_you: true, usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
  ];
  for (let i = 1; i <= 14; i++) {
    kinds.push(
      { kind: "user_message", id: `u-${i}`, content: [{ type: "text", text: `Follow-up ${i}` }], device: "d1", queued: false },
      { kind: "turn_started" },
      { kind: "agent_message", id: `m-${i}`, content: [{ type: "text", text: `Reply ${i} with enough content to push earlier turns out of the viewport.` }] },
      { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
    );
  }
  const events = makeEvents(1, kinds);
  const { tab } = await openInSummary(events, { height: 320 });
  const quietSeq = events.find((e) => e.kind === "agent_message" && e.id === "mq")!.seq;
  await tab.run(`meh.hear({ tell: "find", seq: ${quietSeq}, words: ["Unique"] }); ${frame}`);
  assert.match(await tab.run<string>(`return document.querySelector(".log").innerText`), /Unique quiet marker/);

  await tab.run(`
    const box = document.querySelector(".scroll");
    box.scrollTop = box.scrollHeight;
    ${atRest}
    ${frame}
  `);
  await tab.size(700, 320);
  await tab.run(`${frame}`);
  await tab.run(`
    const box = document.querySelector(".scroll");
    box.scrollTop = 0;
    ${frame}
    ${atRest}
    ${frame}
  `);
  assert.match(await tab.run<string>(`return document.querySelector(".log").innerText`), /Unique quiet marker/, "opened fold on quiet turn remains mountable after scroll-away and resize");

  await tab.run(`meh.hear({ tell: "viewMode", view: "transcript" }); ${frame}`);
  await tab.run(`document.querySelector(".fold > button").click(); ${frame}`);
  await tab.run(`meh.hear({ tell: "viewMode", view: "summary" }); ${frame}`);
  assert.equal(await tab.run<number>(`return document.querySelectorAll(".log .fold").length`), 0, "switching Transcript -> Summary clears stale work fold keys");
  assert.deepEqual(tab.errors, []);
});

test("virtualized empty turns in summary mode do not create phantom marginTop gaps", async () => {
  const kinds: EventKind[] = [];
  for (let i = 0; i < 18; i++) {
    kinds.push(
      { kind: "user_message", id: `u-${i}`, content: [{ type: "text", text: `Turn ${i} request` }], device: "d1", queued: false },
      { kind: "turn_started" },
      { kind: "step", id: `s-${i}`, action: "edit", subject: "MEMORY.md", status: "done", files: [{ path: "MEMORY.md", added: 1, removed: 0 }] },
      { kind: "agent_message", id: `m-${i}`, content: [{ type: "text", text: `Turn ${i} answer with enough prose to give real scroll height across the viewport.` }] },
      { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
      { kind: "memory_changed", content_hash: `mem-${i}` },
      { kind: "user_message", id: `sub-${i}`, content: [{ type: "text", text: "Quiet wake-up" }], device: null, from: { thread: `t-${i}`, title: `Sub ${i}` }, queued: false },
      { kind: "turn_started" },
      { kind: "step", id: `sq-${i}`, action: "read", subject: "MEMORY.md", status: "done" },
      { kind: "agent_message", id: `mq-${i}`, content: [{ type: "text", text: "Nothing to report." }] },
      { kind: "turn_finished", outcome: "finished", nothing_for_you: true, usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
    );
  }
  const events = makeEvents(1, kinds);
  const { tab } = await openInSummary(events, { height: 320 });
  const gaps = await tab.run<number[]>(`
    const turns = [...document.querySelectorAll(".log > .turn:not([data-empty])")];
    const result = [];
    for (let i = 1; i < turns.length; i++) {
      const prev = turns[i - 1].querySelector(".agent .what").getBoundingClientRect();
      const next = turns[i].querySelector(".you .what").getBoundingClientRect();
      result.push(Math.round((next.top - prev.bottom) * 10) / 10);
    }
    return result;
  `);
  assert.ok(gaps.length >= 2, "multiple visible turns rendered in viewport");
  for (const gap of gaps) assert.equal(gap, 24, `expected 24px gap between visible turns, got ${gap}`);

  await tab.run(`const box = document.querySelector(".scroll"); box.scrollTop = 0; ${atRest} ${frame}`);
  const topGaps = await tab.run<number[]>(`
    const turns = [...document.querySelectorAll(".log > .turn:not([data-empty])")];
    const result = [];
    for (let i = 1; i < turns.length; i++) {
      const prev = turns[i - 1].querySelector(".agent .what").getBoundingClientRect();
      const next = turns[i].querySelector(".you .what").getBoundingClientRect();
      result.push(Math.round((next.top - prev.bottom) * 10) / 10);
    }
    return result;
  `);
  assert.ok(topGaps.length >= 2);
  for (const gap of topGaps) assert.equal(gap, 24, `expected 24px gap at top, got ${gap}`);
  assert.deepEqual(tab.errors, []);
});

test("searching a pre-turn from-thread message in summary mode reveals it instead of jumping to an empty turn", async () => {
  const events = makeEvents(1, [
    { kind: "user_message", id: "u1", content: [{ type: "text", text: "Kick off" }], device: "d1", queued: false },
    { kind: "turn_started" },
    { kind: "agent_message", id: "m1", content: [{ type: "text", text: "Started." }] },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
    {
      kind: "user_message",
      id: "sub-orphan",
      content: [{ type: "text", text: 'From the thread "Helper", not the person:\n\nNeedle in pre-turn message.' }],
      device: null,
      from: { thread: "t-helper", title: "Helper" },
      queued: false,
    },
  ]);
  const { tab } = await openInSummary(events);
  assert.equal(await tab.run<number>(`return document.querySelectorAll('[data-key="sub-orphan"]').length`), 0, "hidden before search");
  await tab.run(`meh.hear({ tell: "find", seq: 5, words: ["Needle"] }); ${frame}`);
  const revealed = await tab.run<{ found: boolean; height: number; text: string }>(`
    const node = document.querySelector('[data-key="sub-orphan"]');
    return {
      found: !!node,
      height: node ? node.getBoundingClientRect().height : 0,
      text: node ? node.innerText : "",
    };
  `);
  assert.equal(revealed.found, true, "pre-turn from-thread message is rendered on find");
  assert.ok(revealed.height > 10, `revealed message has real height, got ${revealed.height}`);
  assert.match(revealed.text, /Needle in pre-turn message/);
  assert.deepEqual(tab.errors, []);
});

test("collapsing a revealed settled summary fold anchors cleanly without jumping scroll", async () => {
  const filler = many(8, NOW).events;
  const start = filler.length + 1;
  const notes = Array.from({ length: 12 }, (_, i): EventKind => ({ kind: "agent_message", id: `m-work-${i}`, content: [{ type: "text", text: `Detailed step note ${i + 1} with enough lines to make the expanded fold taller than the viewport.` }] }));
  const targetTurn = makeEvents(start, [
    { kind: "user_message", id: "u-anchor", content: [{ type: "text", text: "Anchor prompt above fold" }], device: "d1", queued: false },
    { kind: "turn_started" },
    ...notes,
    { kind: "step", id: "s-work", action: "read", subject: "notes.md", status: "done" },
    { kind: "agent_message", id: "m-answer", content: [{ type: "text", text: LONG_ANALYSIS }] },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
  ]);
  const trailing = many(6, NOW + 1_000_000).events.map((event, idx) => ({
    ...event,
    seq: start + targetTurn.length + idx,
  }));
  const events = [...filler, ...targetTurn, ...trailing];
  const { tab } = await openInSummary(events, { height: 340 });
  await tab.run(`meh.hear({ tell: "find", seq: ${start + 2}, words: ["Detailed"] }); ${frame}`);
  await tab.run(`
    const fold = document.querySelector('[data-key="u-anchor"] ~ .fold');
    const box = document.querySelector(".scroll");
    box.scrollTop += fold.getBoundingClientRect().top - box.getBoundingClientRect().top - 60;
    ${atRest}
  `);
  const before = await tab.run<number>(`return document.querySelector('[data-key="u-anchor"]').getBoundingClientRect().top`);
  await tab.run(`document.querySelector('[data-key="u-anchor"] ~ .fold > button').click(); ${frame}`);
  const after = await tab.run<number>(`return document.querySelector('[data-key="u-anchor"]').getBoundingClientRect().top`);
  assert.ok(Math.abs(after - before) < 2, `collapsing settled summary fold jumped scroll: ${before} -> ${after}`);
  assert.doesNotMatch(await tab.run<string>(`return document.querySelector(".log").innerText`), /Detailed step note/);
  assert.deepEqual(tab.errors, []);
});

test("clicking a sent file reply quote includes line range for code/text files and omits it for markdown", async () => {
  const events = makeEvents(1, [
    {
      kind: "user_message",
      id: "u-file-reply",
      content: [{ type: "text", text: "Please check these lines." }],
      device: "d1",
      queued: false,
      reply_to: {
        to: { is: "file", path: "files/notes.txt", name: "notes.txt" },
        part: { is: "selection", from: 12, to: 18 },
        excerpt: "important section",
      },
    },
    {
      kind: "user_message",
      id: "u-md-reply",
      content: [{ type: "text", text: "Please check this heading." }],
      device: "d1",
      queued: false,
      reply_to: {
        to: { is: "file", path: "docs/plan.md", name: "plan.md" },
        part: { is: "selection", from: 7, to: 7 },
        excerpt: "heading text",
      },
    },
    { kind: "turn_started" },
    { kind: "agent_message", id: "m-file-reply", content: [{ type: "text", text: "Checked." }] },
    { kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } },
  ]);
  const { tab } = await openInSummary(events);
  await tab.run(`for (const btn of document.querySelectorAll(".reply-quote")) btn.click();`);
  const openCalls = await tab.run<{ call: string; name?: string; detail?: string }[]>(
    `return posted.filter((msg) => msg.call === "openPanel" && msg.name === "file")`,
  );
  assert.deepEqual(
    openCalls.map((call) => call.detail),
    ["files/notes.txt:12-18", "docs/plan.md"],
  );
  assert.deepEqual(tab.errors, []);
});
