import assert from "node:assert/strict";
import { test } from "node:test";
import { many } from "../../dev/script.ts";
import type { Event, EventKind, Platform } from "../../src/proto.ts";
import type { Tab } from "./chrome.ts";
import { NOW, calls, frame, hostForTests } from "./host.ts";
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
  const step2: EventKind = { kind: "step", id: `s2-${startSeq}`, action: "edit", subject: "MEMORY.md", status: "done" };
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
    { seq: startSeq + 5, at_ms: NOW + (startSeq + 5) * 60_000, kind: "skipped", last: startSeq + 5, steps: 1, failed: 0 },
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
      s.summary = { ...s.summary, seq: events.at(-1)!.seq };
    },
  });
  await tab.run(`meh.hear({ tell: "viewMode", view: "summary" }); ${frame}`);
  return { tab, scene };
}

const visibleProse = (tab: Tab) =>
  tab.run<string[]>(`return [...document.querySelectorAll(".log .agent")].map((node) => node.innerText.trim())`);

test("summary mode renders identical visible items whether whole or outlined, and hovering a fold never changes visible prose", async () => {
  const whole = summaryTurn(1, false);
  const short = summaryTurn(1, true);

  const { tab: wholeTab } = await openInSummary(whole);
  const wholeProse = await visibleProse(wholeTab);
  assert.deepEqual(wholeProse, [LONG_ANALYSIS, "Done!"]);
  assert.deepEqual(wholeTab.errors, []);

  const { tab: shortTab } = await openInSummary(short);
  const beforeHover = await visibleProse(shortTab);
  assert.deepEqual(beforeHover, wholeProse);

  await shortTab.run(`document.querySelector(".fold > button").dispatchEvent(new PointerEvent("pointerenter")); ${frame}`);
  const asked = (await calls(shortTab)).filter((c) => c.call === "needTurn");
  assert.equal(asked.length, 1);
  await shortTab.run(`meh.hear({ tell: "turn", seq: ${asked[0]!.seq}, events: ${JSON.stringify(whole)} }); ${frame}`);

  assert.deepEqual(await visibleProse(shortTab), wholeProse, "hovering a fold must never change visible prose");
  assert.deepEqual(shortTab.errors, []);
});

test("loading older turns while reading inside an open fold in summary mode does not jump scroll position", async () => {
  const older = many(16, NOW).events;
  const start = older.length + 1;
  const tail = [
    ...summaryTurn(start, false),
    ...summaryTurn(start + 9, false),
  ];
  const { tab } = await openInSummary(tail, { height: 320 });
  await tab.run(`document.querySelectorAll(".fold > button")[0].click(); ${frame}`);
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

test("summary mode suppresses live thinking text while keeping calm inline fold status, and toggling restores it", async () => {
  const events = makeEvents(1, [
    { kind: "user_message", id: "u1", content: [{ type: "text", text: "Check logs" }], device: "d1", queued: false },
    { kind: "turn_started" },
  ]);
  const { tab } = await openInSummary(events);
  await tab.run(`meh.hear({ tell: "live", live: { live: "thinking", summary: "Analyzing stack trace" } }); ${frame}`);
  assert.equal(await tab.run<boolean>(`return !!document.querySelector(".now-thought")`), false);
  assert.equal(await tab.run<string>(`return document.querySelector(".fold-status")?.textContent ?? ""`), "Thinking");

  await tab.run(`meh.hear({ tell: "viewMode", view: "transcript" }); ${frame}`);
  assert.equal(await tab.run<string>(`return document.querySelector(".now-thought-text")?.textContent ?? ""`), "Analyzing stack trace");

  await tab.run(`meh.hear({ tell: "viewMode", view: "summary" }); ${frame}`);
  assert.equal(await tab.run<boolean>(`return !!document.querySelector(".now-thought")`), false);
  assert.equal(await tab.run<string>(`return document.querySelector(".fold-status")?.textContent ?? ""`), "Thinking");
  assert.deepEqual(tab.errors, []);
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
    box.scrollTop += node.getBoundingClientRect().top - box.getBoundingClientRect().top - 60;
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
    box.scrollTop += node.getBoundingClientRect().top - box.getBoundingClientRect().top - 60;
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

test("expanded summary fold indents work after the promoted answer", async () => {
  const events = summaryTurn(1, false);
  const { tab } = await openInSummary(events);
  await tab.run(`document.querySelector(".fold > button").click(); ${frame}`);
  const memInside = await tab.run<boolean>(`
    const mem = [...document.querySelectorAll(".log .line")].find((node) => node.textContent.includes("Memory updated"));
    return !!mem?.classList.contains("inside");
  `);
  assert.equal(memInside, true, "trailing folded work after the promoted answer stays indented under the fold");
  assert.deepEqual(tab.errors, []);
});
