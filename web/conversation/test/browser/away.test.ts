import assert from "node:assert/strict";
import { test } from "node:test";
import { many } from "../../dev/script.ts";
import type { Event, Platform } from "../../src/proto.ts";
import { outlined, told } from "../from-rust.ts";
import type { Tab } from "./chrome.ts";
import { NOW, calls, frame, hostForTests } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

const older = many(20, NOW).events;
const later = (events: Event[]) => events.map((event): Event => {
  const seq = event.seq + older.length;
  return event.kind === "skipped" ? { ...event, seq, last: event.last + older.length } : { ...event, seq };
});
const SHORT = later(outlined);
const WHOLE = later(told);
const [first, second] = SHORT.filter((event) => event.kind === "turn_finished").map(({ seq }) => seq) as [number, number];

const open = (events = [...older, ...SHORT], height = 900, platform: Platform = "desktop") => host.open("long", {
  height,
  ticks: true,
  platform,
  edit: (scene) => {
    const last = WHOLE.at(-1)!.seq;
    Object.assign(scene, { events, summary: { ...scene.summary, seq: last } });
  },
});

const asked = async (tab: Tab) => (await calls(tab)).flatMap((call) => (call.call === "needTurn" ? [call.seq] : []));
const brings = (tab: Tab, seq: number, from: number, to: number) =>
  tab.run(`meh.hear({ tell: "turn", seq: ${seq}, events: ${JSON.stringify(WHOLE.filter((event) => event.seq >= from && event.seq <= to))} }); ${frame}`);
const fold = (nth: number) => `[...document.querySelectorAll(".fold > button")].at(${nth})`;
const topOf = (tab: Tab, node: string) => tab.run<number>(`return ${node}.getBoundingClientRect().top`);
const says = (tab: Tab) => tab.run<string>(`return document.querySelector(".log").innerText`);

test("a folded turn says how long it took before its work is here, and opening it brings it", async () => {
  const { tab } = await open();
  assert.match(await tab.run(`return ${fold(-2)}.innerText`), /^Worked for [^,]*$/);
  assert.deepEqual(await asked(tab), []);
  await tab.run(`document.querySelector(".scroll").scrollTop -= 200; ${frame}`);
  const before = await topOf(tab, fold(-2));
  await tab.run(`${fold(-2)}.click(); ${frame}`);
  const [seq] = await asked(tab);
  assert.equal(SHORT.find((event) => event.seq === seq)?.kind, "skipped");
  assert.match(await says(tab), /Loading\./);
  await brings(tab, seq!, first + 1, second);
  const said = await says(tab);
  assert.match(said, /Running them\./);
  assert.doesNotMatch(said, /Loading\./);
  assert.ok(Math.abs((await topOf(tab, fold(-2))) - before) < 1, "it stays where you clicked");
  assert.deepEqual(await asked(tab), [seq]);
  assert.deepEqual(tab.errors, []);
});

test("its work is on its way as soon as you point at it, and asked for once", async () => {
  const { tab } = await open();
  await tab.run(`${fold(-2)}.dispatchEvent(new PointerEvent("pointerenter")); ${frame}`);
  const [seq] = await asked(tab);
  await tab.run(`${fold(-2)}.click(); ${frame}`);
  assert.deepEqual(await asked(tab), [seq]);
  await brings(tab, seq!, first + 1, second);
  assert.match(await says(tab), /Running them\./);
  assert.deepEqual(tab.errors, []);
});

test("work that can't be loaded says so, and you can try again", async () => {
  const { tab } = await open();
  await tab.run(`${fold(-2)}.click(); ${frame}`);
  const [seq] = await asked(tab);
  await tab.run(`meh.hear({ tell: "turn", seq: ${seq}, events: null }); ${frame}`);
  assert.match(await says(tab), /Couldn't load this\. Try again/);
  await tab.run(`[...document.querySelectorAll(".log .line .link")].find((node) => node.textContent === "Try again").click(); ${frame}`);
  assert.deepEqual(await asked(tab), [seq, seq]);
  await brings(tab, seq!, first + 1, second);
  assert.match(await says(tab), /Running them\./);
  assert.deepEqual(tab.errors, []);
});

test("older turns come in above what you read, which stays put", async () => {
  const { tab } = await open(SHORT, 300);
  assert.match(await tab.run("return document.querySelector('main').firstElementChild.innerText"), /Loading\./);
  await tab.run(`document.querySelector(".scroll").scrollTop = 80; ${atRest}`);
  const answer = `[...document.querySelectorAll(".agent p")].find((node) => node.textContent === "Here's what I'd do.")`;
  const before = await topOf(tab, answer);
  const height = await tab.run<number>("return document.querySelector('.scroll').scrollHeight");
  await tab.run(`meh.hear({ tell: "older", events: ${JSON.stringify(older)} }); ${frame}`);
  assert.ok(Math.abs((await topOf(tab, answer)) - before) < 1);
  assert.ok((await tab.run<number>("return document.querySelector('.scroll').scrollHeight")) > height + 1000);
  assert.equal(await tab.run("return document.querySelector('main').firstElementChild.hidden"), true);
  await tab.run(`document.querySelector(".scroll").scrollTop = 0; ${atRest}`);
  assert.equal(await tab.run("return document.querySelector('.turn').getBoundingClientRect().top >= 0"), true);
  assert.deepEqual(tab.errors, []);
});

test("on a phone, nothing stops a glide through turns that aren't drawn yet, and what you read stays put", async () => {
  const { tab } = await open([...many(60, NOW).events.map((event) => ("content" in event && event.kind === "agent_message" ? { ...event, content: [{ type: "text" as const, text: "One\n\n".repeat((event.seq % 7) * 4 + 1) }] } : event))], 300, "mobile");
  const seen = await tab.run<{ stopped: number[]; jumped: number; gave: number; slack: string; moved: number }>(`
    const box = document.querySelector(".scroll"), log = document.querySelector(".log");
    const { get, set } = Object.getOwnPropertyDescriptor(Element.prototype, "scrollTop");
    const stopped = [];
    const glide = (to) => set.call(box, to);
    Object.defineProperty(box, "scrollTop", { configurable: true, get, set(to) { const from = get.call(box); set.call(box, to); if (Math.abs(get.call(box) - from) >= 1) stopped.push(get.call(box) - from); } });
    const touched = document.querySelector(".agent p");
    touched.dispatchEvent(new TouchEvent("touchstart", { bubbles: true }));
    glide(get.call(box) - 60); ${frame}
    touched.dispatchEvent(new TouchEvent("touchend", { bubbles: true }));
    let jumped = 0, gave = 0;
    const inSight = () => [...document.querySelectorAll(".turn")].filter((turn) => turn.offsetHeight && turn.getBoundingClientRect().top < 300).at(-1);
    for (let left = 90; left; left--) {
      const turn = inSight(), { bottom } = turn.getBoundingClientRect();
      glide(get.call(box) - 40);
      await new Promise(requestAnimationFrame);
      if (turn.isConnected) jumped = Math.max(jumped, Math.abs(turn.getBoundingClientRect().bottom - bottom - 40));
      gave = Math.max(gave, Math.abs(parseFloat(log.style.marginTop) || 0));
    }
    const during = [...stopped];
    const turn = inSight(), { bottom } = turn.getBoundingClientRect();
    ${atRest}
    return { stopped: during, jumped, gave, slack: log.style.marginTop, moved: Math.abs(turn.getBoundingClientRect().bottom - bottom) };`);
  assert.deepEqual(seen.stopped, [], "the page leaves the scroll position alone");
  assert.ok(seen.gave > 1, "some turns were taller or shorter than the space kept for them");
  assert.ok(seen.jumped < 2, `it jumped ${seen.jumped} px`);
  assert.equal(seen.slack, "");
  assert.ok(seen.moved < 2, `it moved ${seen.moved} px once still`);
  assert.deepEqual(tab.errors, []);
});

for (const platform of ["desktop", "mobile"] as const)
  test(`a scroll the page hasn't heard of yet isn't taken back when something else changes, on ${platform}`, async () => {
    for (const [fromEnd, by] of [[400, -40], [400, 40], [60, 40]] as const) {
      const { tab } = await open([...older, ...SHORT], 300, platform);
      const moved = await tab.run<number>(`
        const box = document.querySelector(".scroll"), touched = document.querySelector(".agent p");
        if (${platform === "mobile"}) touched.dispatchEvent(new TouchEvent("touchstart", { bubbles: true }));
        box.scrollTop -= ${fromEnd}; ${frame}
        const turn = [...document.querySelectorAll(".turn")].find((turn) => turn.getBoundingClientRect().bottom > 0), { bottom } = turn.getBoundingClientRect();
        box.scrollTop += ${by};
        meh.hear({ tell: "inset", bottom: 8, joined: false });
        return turn.getBoundingClientRect().bottom - bottom;`);
      assert.ok(Math.abs(moved + by) < 2, `${fromEnd} px from the end, it moved ${moved} px, not ${-by}`);
      assert.deepEqual(tab.errors, []);
    }
  });

test("on a phone, older turns wait until the scrolling has come to rest", async () => {
  const { tab } = await open(SHORT, 300, "mobile");
  const height = () => tab.run<number>("return document.querySelector('.scroll').scrollHeight");
  await tab.run(`document.querySelector(".scroll").scrollTop = 80; ${atRest}
    window.touched = document.querySelector(".agent p");
    touched.dispatchEvent(new TouchEvent("touchstart", { bubbles: true }));`);
  const before = await height();
  await tab.run(`meh.hear({ tell: "older", events: ${JSON.stringify(older)} }); ${atRest}`);
  assert.equal(await height(), before, "a finger holds it");
  const waited = await tab.run<number>(`touched.dispatchEvent(new TouchEvent("touchend", { bubbles: true }));
    const box = document.querySelector(".scroll");
    let moved = performance.now();
    box.addEventListener("scroll", () => { if (box.scrollHeight < ${before} + 1000) moved = performance.now(); });
    for (let left = 10; left; left--) {
      ${frame}
      if (box.scrollHeight > ${before} + 1000) break;
      box.scrollTop -= 4;
    }
    while (box.scrollHeight < ${before} + 1000) await new Promise(requestAnimationFrame);
    return performance.now() - moved;`);
  assert.ok(waited >= 140, `it came ${waited} ms after the last move`);
  await tab.run(frame);
  const answer = `[...document.querySelectorAll(".agent p")].find((node) => node.textContent === "Here's what I'd do.")`;
  const top = await topOf(tab, answer);
  await tab.run(atRest);
  assert.ok(Math.abs((await topOf(tab, answer)) - top) < 1);
  assert.deepEqual(tab.errors, []);
});

test("a place in a turn that isn't here yet is found once it is", async () => {
  const { tab, scene } = await open(SHORT);
  const place = { key: older.find((event) => event.kind === "user_message")!.id, offset: 40 };
  await tab.run(`meh.hear({ tell: "load", thread: ${JSON.stringify(scene.thread)}, summary: ${JSON.stringify(scene.summary)}, events: ${JSON.stringify(SHORT)}, place: ${JSON.stringify(place)}, sending: [], picturesHere: [] });
    meh.hear({ tell: "older", events: ${JSON.stringify(older)} }); ${frame}`);
  const at = await topOf(tab, `document.querySelector('[data-key="${place.key}"]')`);
  assert.ok(at >= 0 && at < 200, String(at));
  assert.deepEqual(tab.errors, []);
});

test("what's being written goes on while a turn above it comes in", async () => {
  const { tab } = await open();
  await tab.run(`meh.hear({ tell: "live", live: { live: "text", message: "m", append: "Half of it\\n\\nis" } }); ${frame} ${fold(-1)}.click(); ${fold(-2)}.click(); ${frame}`);
  const [seq] = await asked(tab);
  await brings(tab, seq!, first + 1, second);
  await tab.run(`meh.hear({ tell: "live", live: { live: "text", message: "m", append: " here.\\n\\nAnd" } }); ${frame}`);
  assert.match(await says(tab), /Half of it\s+is here\./);
  assert.deepEqual(tab.errors, []);
});

test("finding something in work that isn't here brings it and goes there", async () => {
  const { tab } = await open();
  const run = WHOLE.find((event) => event.kind === "step" && event.id === "a" && event.status === "failed")!;
  await tab.run(`meh.hear({ tell: "find", seq: ${run.seq}, words: ["make"] }); ${frame}`);
  const [seq] = await asked(tab);
  await brings(tab, seq!, older.length + 1, first);
  assert.equal(await tab.run("return [...CSS.highlights.get('found')].map(String)[0]"), "make");
  assert.deepEqual(tab.errors, []);
});

test("something in work that can't be loaded is found by its turn", async () => {
  const { tab } = await open();
  await tab.run(`meh.hear({ tell: "find", seq: ${older.length + 5}, words: ["make"] }); ${frame}`);
  const [seq] = await asked(tab);
  await tab.run(`meh.hear({ tell: "turn", seq: ${seq}, events: null }); ${frame}`);
  const top = await topOf(tab, `document.querySelector('[data-key="turn ${older.length + 2}"]')`);
  assert.ok(top > -400 && top < 900, String(top));
  assert.deepEqual(tab.errors, []);
});

test("older turns are requested only when scrolling near the top, restoring a place, or finding", async () => {
  const all = many(80, NOW).events;
  const cut = (after: number) => all.findIndex((event, i) => i >= after && event.kind === "turn_finished") + 1;
  const midAt = cut(Math.floor(all.length / 4));
  const tailAt = cut(Math.floor(all.length / 2));
  const middle = all.slice(midAt, tailAt);
  const tail = all.slice(tailAt);
  const tailFirst = tail[0]!.seq;
  const middleFirst = middle[0]!.seq;
  const needOlder = async (tab: Tab) => (await calls(tab)).flatMap((call) => (call.call === "needOlder" ? [call.before] : []));

  const { tab, scene } = await open(tail, 600);
  assert.deepEqual(await needOlder(tab), [], "at the bottom of a tall tail, nothing asks for older turns");

  await tab.run(`document.querySelector(".scroll").scrollTop = 200; ${frame}`);
  assert.deepEqual(await needOlder(tab), [tailFirst]);

  await tab.run(`document.querySelector(".scroll").scrollTop = 100; ${frame}`);
  assert.deepEqual(await needOlder(tab), [tailFirst], "asked once per boundary");

  await tab.run(`meh.hear({ tell: "older", events: ${JSON.stringify(middle)} }); ${frame}`);
  assert.deepEqual(await needOlder(tab), [tailFirst], "after older turns grow above, still away from the new top");

  await tab.run(`document.querySelector(".scroll").scrollTop = 100; ${frame}`);
  assert.deepEqual(await needOlder(tab), [tailFirst, middleFirst]);
  assert.deepEqual(tab.errors, []);

  const target = middle.findLast((event) => event.kind === "user_message")!;
  const place = { key: target.id, offset: 40 };
  await tab.run(`posted.length = 0; meh.hear({ tell: "load", thread: ${JSON.stringify(scene.thread)}, summary: ${JSON.stringify({ ...scene.summary, seq: tail.at(-1)!.seq })}, events: ${JSON.stringify(tail)}, place: ${JSON.stringify(place)}, sending: [], picturesHere: [] }); ${frame}`);
  assert.deepEqual(await needOlder(tab), [tailFirst]);
  await tab.run(`meh.hear({ tell: "older", events: ${JSON.stringify(middle)} }); ${frame}`);
  assert.deepEqual(await needOlder(tab), [tailFirst], "stops requesting once place is found");
  assert.deepEqual(tab.errors, []);

  const { tab: findTab } = await open(tail, 600);
  assert.deepEqual(await needOlder(findTab), []);
  await findTab.run(`meh.hear({ tell: "find", seq: ${target.seq}, words: ["Fix"] }); ${frame}`);
  assert.deepEqual(
    (await calls(findTab)).flatMap((call) =>
      call.call === "needOlder" ? [{ before: call.before, until: call.until }] : [],
    ),
    [{ before: tailFirst, until: target.seq }],
  );
  assert.deepEqual(findTab.errors, []);

  const questionId = "01000000000000000000000099";
  const lastSeq = tail.at(-1)!.seq;
  const tailWithQuestion: Event[] = [
    ...tail,
    {
      seq: lastSeq + 1,
      at_ms: NOW,
      kind: "asked",
      id: questionId,
      question: "Ship it?",
      choices: ["Yes", "No"],
      pick: null,
    },
  ];
  const { tab: qTab, scene: qScene } = await open(tailWithQuestion, 600);
  await qTab.run(`posted.length = 0; meh.hear({ tell: "load", thread: ${JSON.stringify(qScene.thread)}, summary: ${JSON.stringify({ ...qScene.summary, seq: lastSeq + 1, question: questionId, choices: ["Yes", "No"], asked: "Ship it?" })}, events: ${JSON.stringify(tailWithQuestion)}, place: ${JSON.stringify(place)}, sending: [], picturesHere: [] }); ${frame}`);
  assert.deepEqual(await needOlder(qTab), [], "an open question card must not loop needOlder for a saved place");
  assert.deepEqual(qTab.errors, []);

  const { tab: stripTab, scene: stripScene } = await open(tail, 600);
  await stripTab.run(`posted.length = 0; meh.hear({ tell: "strip", on: true }); meh.hear({ tell: "load", thread: ${JSON.stringify(stripScene.thread)}, summary: ${JSON.stringify({ ...stripScene.summary, seq: lastSeq })}, events: ${JSON.stringify(tail)}, place: ${JSON.stringify(place)}, sending: [], picturesHere: [] }); ${frame}`);
  await stripTab.run(`meh.hear({ tell: "strip", on: false }); ${frame}`);
  assert.deepEqual(await needOlder(stripTab), [tailFirst], "leaving strip mode restores an older saved place");
  await stripTab.run(`meh.hear({ tell: "older", events: ${JSON.stringify(middle)} }); ${frame}`);
  const at = await topOf(stripTab, `document.querySelector('[data-key="${place.key}"]')`);
  assert.ok(at >= 0 && at < 250, `restored place should be visible, got ${at}`);
  assert.deepEqual(stripTab.errors, []);

  const { tab: mobileTab } = await open(tail, 600, "mobile");
  await mobileTab.run(`meh.hear({ tell: "find", seq: ${target.seq}, words: ["Fix"] }); ${frame}`);
  const beforeH = await mobileTab.run<number>("return document.querySelector('.scroll').scrollHeight");
  await mobileTab.run(`meh.hear({ tell: "older", events: ${JSON.stringify(middle)} }); ${frame}`);
  const afterH = await mobileTab.run<number>("return document.querySelector('.scroll').scrollHeight");
  assert.ok(afterH > beforeH + 500, "mobile older while jumping applies immediately without waiting for whenStill");
  assert.deepEqual(mobileTab.errors, []);
});

test("a miniature shows the total until inspection brings the actual times", async () => {
  const { tab } = await open();
  const ridge = `${fold(-2)}.parentElement.querySelector(".mountains")`;
  const label = () => tab.run<string>(`return ${ridge}.getAttribute("aria-valuetext")`);
  assert.equal(await tab.run(`return ${ridge}.checkVisibility()`), true);
  assert.match(await label(), /^\d+ tool calls?$/);
  assert.deepEqual(await asked(tab), []);
  await tab.run(`${ridge}.dispatchEvent(new FocusEvent("focus")); ${frame}`);
  const [seq] = await asked(tab);
  assert.ok(seq);
  await brings(tab, seq, first + 1, second);
  assert.match(await label(), /^\d+:\d\d/);
  assert.equal(await tab.run(`return ${fold(-2)}.getAttribute("aria-expanded")`), "false");
  assert.equal(await tab.run(`return ${ridge}.getAnimations({subtree: true}).length`), 0);
});

test("loading the timeline keeps the inspection under a stationary pointer", async () => {
  const { tab } = await open();
  const ridge = `${fold(-2)}.parentElement.querySelector(".mountains")`;
  await tab.run(`
    const node = ${ridge};
    const clientX = node.getBoundingClientRect().left + 2;
    node.dispatchEvent(new PointerEvent("pointerenter", { clientX }));
    node.dispatchEvent(new PointerEvent("pointermove", { clientX }));
    ${frame}
  `);
  const [seq] = await asked(tab);
  assert.ok(seq);
  await brings(tab, seq, first + 1, second);
  assert.equal(await tab.run(`return ${ridge}.firstElementChild.matches(".inspected")`), true);
});
