import assert from "node:assert/strict";
import { test } from "node:test";
import type { Event } from "../../src/proto.ts";
import type { Tab } from "./chrome.ts";
import { frame, hostForTests } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

const isOff = (tab: Tab, isOffline: boolean) => tab.run(`meh.hear({ tell: "computer", name: "atlas", isOffline: ${isOffline} }); ${frame}`);
const all = (tab: Tab, nodes: string) => tab.run<string[]>(`return [...document.querySelectorAll(${JSON.stringify(nodes)})].map((node) => node.textContent)`);
const opensAll = `
  document.querySelectorAll(".fold .act:enabled").forEach((b) => b.click()); ${atRest}
  document.querySelectorAll(".step-line[aria-expanded=false]").forEach((b) => b.click()); ${atRest}`;
const text = (tab: Tab) => tab.run<string>(`return document.querySelector(".log").textContent`);
const again = `document.querySelectorAll(".log .link").forEach((b) => b.textContent === "Try again" && b.click()); ${atRest}`;

test("what was cleared is one line where it was, and nothing says so about a step before it's opened", async () => {
  const { tab } = await host.open("cleared", { height: 3000 });
  await tab.run(atRest);
  assert.deepEqual(await all(tab, ".gone"), ["Image cleared", "settings-1.png cleared", "4 screenshots cleared", "One refresh for a burst cleared"]);
  assert.deepEqual(await all(tab, ".you .gone"), ["Image cleared"]);
  assert.doesNotMatch(await text(tab), /Output cleared|No output|Couldn't load/);
  assert.equal((await all(tab, ".tile")).length, 1, "the one after it was restored is still there");
  assert.deepEqual(tab.errors, []);
});

test("an opened step tells what was cleared from what never was", async () => {
  const { tab } = await host.open("cleared", { height: 3000 });
  await tab.run(opensAll);
  assert.deepEqual(await all(tab, ".entry:has(.used) .gone"), ["settings-7.png cleared"], "a page that was closed");
  const steps = await all(tab, ".output");
  const ends = steps.map((said) => said.match(/(The rest and its output were cleared|Output cleared|No output)/)?.[0] ?? null);
  assert.deepEqual(ends, ["Output cleared", "No output", "Output cleared", "The rest and its output were cleared", "Output cleared", "Output cleared", null]);
  assert.match(steps[2]!, /It ended with exit\scode\s1\.$/);
  assert.match(steps[3]!, /^\$ python3.*…The rest/s);
  assert.match(steps[6]!, /Checked 214 files/);
});

test("a command that's still running doesn't say that it had no output", async () => {
  const { tab, scene } = await host.open("finished", {
    edit: ({ events }) => events.forEach((event: Event) => event.kind === "step" && event.action === "run" && Object.assign(event, { status: "running", result: [] })),
  });
  assert.ok(scene.events.some((event) => event.kind === "step" && event.action === "run"));
  await tab.run(opensAll);
  assert.doesNotMatch(await text(tab), /No output/);
});

test("some pictures can be cleared while others stay", async () => {
  const { tab } = await host.open("partlyCleared");
  await tab.run(atRest);
  assert.deepEqual(await all(tab, ".gone"), ["5 screenshots cleared"]);
  assert.equal((await all(tab, ".tile img")).length, 2);
  await tab.run(`document.querySelector(".tile").click(); ${atRest}`);
  assert.equal((await all(tab, ".viewer-strip button")).length, 2);
});

test("a device that's off never looks as if something was cleared, and you can try again", async () => {
  const { tab } = await host.open("offline", { height: 1600 });
  await tab.run(`window.kept = steps; window.steps = {}; ${opensAll}`);
  await isOff(tab, true);
  const why = await all(tab, ".why-not");
  assert.deepEqual(why, Array(4).fill("atlas is offline."), "a step, two pictures and a page");
  assert.deepEqual(await all(tab, ".gone"), []);
  assert.doesNotMatch(await text(tab), /cleared|No output/i);

  const onTop = `(() => { const at = document.querySelector(".tile .link").getBoundingClientRect(); return document.elementFromPoint(at.x + at.width / 2, at.y + at.height / 2).textContent; })()`;
  assert.equal(await tab.run(`document.querySelector(".tile .link").scrollIntoView({ block: "center" }); ${atRest} return ${onTop}`), "Try again");

  await tab.run(again);
  assert.deepEqual(await all(tab, ".why-not"), Array(4).fill("atlas is offline."), "it's still off");
  await tab.run(`window.steps = kept; const real = fetch; window.fetch = (from) => real(String(from).replace("away-", "cleared-"))`);
  await isOff(tab, false);
  await tab.run(atRest);
  assert.deepEqual(await all(tab, ".why-not"), [], "it's back, so nobody has to ask again");
  assert.deepEqual(await all(tab, ".gone"), ["Image cleared", "settings-1.png cleared", "One refresh for a burst cleared"]);
  assert.match(await text(tab), /Checked 214 files/);
});

test("a small picture on a device that's off can be tried again", async () => {
  const { tab } = await host.open("offline", {
    height: 1600,
    edit: ({ events }) => events.forEach((event: Event) => event.kind === "step" && Object.assign(event, { result: [{ type: "image", mime: "image/png", name: "a.png", data: { blob: { id: "away-9", bytes: 9 } } }] })),
  });
  await isOff(tab, true);
  await tab.run(opensAll);
  assert.equal(await tab.run(`${atRest} const at = document.querySelector(".steps > .gallery .link").getBoundingClientRect(); return document.elementFromPoint(at.x + at.width / 2, at.y + at.height / 2).textContent`), "Try again");
});

test("several pictures on a device that's off say so once", async () => {
  const { tab } = await host.open("severalOffline", { width: 360 });
  await isOff(tab, true);
  await tab.run(atRest);
  assert.deepEqual(await all(tab, ".not-now"), ["atlas is offline. Try again"]);
  assert.equal((await all(tab, ".tile")).length, 4);
});

test("you're still at the end when a row of cleared pictures makes room for the next ones", async () => {
  const layOutHalfway = `
    const insert = Node.prototype.insertBefore;
    Node.prototype.insertBefore = function (...given) {
      if (this.className?.startsWith?.("tiles") && !this.children.length) (window.tops ??= []).push(document.querySelector(".scroll")?.scrollTop);
      return insert.apply(this, given);
    };`;
  const answerARowAtOnce = `
    const real = fetch, row = [];
    window.fetch = async (...given) => {
      const answer = await real(...given);
      await new Promise((go) => row.push(go) % 4 || row.splice(0).forEach((go) => go()));
      return answer;
    };`;
  const { tab } = await host.open("partlyCleared", {
    before: `{ ${layOutHalfway} ${answerARowAtOnce} }`,
    width: 402,
    height: 420,
    edit: ({ events }) => events.forEach((event: Event) => event.kind === "user_message" && (event.content = [{ type: "text", text: Array(9).fill("Show me every page.").join("\n\n") }])),
  });
  await tab.run(atRest);
  const [, halfway] = await tab.run<number[]>("return window.tops");
  const [left, isLatest, top] = await tab.run<[number, boolean, number]>("const b = document.querySelector('.scroll'); return [b.scrollHeight - b.scrollTop - b.clientHeight, document.querySelector('.latest').hidden, b.scrollTop]");
  assert.ok(left <= 1 && isLatest, `${left} left`);
  assert.ok(halfway! > 0 && halfway! < top - 48, `the browser moved the page halfway: ${halfway} of ${top}`);
});
