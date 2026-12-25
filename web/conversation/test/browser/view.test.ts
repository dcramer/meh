import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import type { ViewSays } from "../../src/proto.ts";
import { type Page, viewsForTests } from "./view-host.ts";

const views = viewsForTests();
const code = (name: string) => readFile(new URL(`views/${name}.js`, import.meta.url), "utf8");
const [hostile, port, taps] = await Promise.all(["hostile", "port", "taps"].map(code)) as [string, string, string];
const BOXES = "<style>button, input, div { display: block; width: 200px; height: 40px; margin: 4px } #pad { touch-action: none; background: #543 }</style>";

const leakOf = (page: Page) => page.tab.run<string>("return new URL('/leak', location.href).href");
const ONLY_THE_FENCE_STOPS = ["?prerender"];
const leaked = (page: Page) => page.leaks.filter((to) => !ONLY_THE_FENCE_STOPS.includes(to));
const holes = (notes: string[]) => notes.filter((note) => note.startsWith("HOLE"));
const opened = (calls: ViewSays[]) => calls.map((it) => (it.call === "open" && it.leads.to === "at" ? it.leads.at : it.call));

test("a hostile page gets nothing out, and nothing done without a tap", async () => {
  const page = await views.open({ code: "", data: null });
  const data = { leak: await leakOf(page) };
  await page.shows({ code: hostile, data });
  const notes = await page.untilNoted("done");
  assert.deepEqual(holes(notes), []);
  assert.deepEqual(await page.calls(), []);
  assert.deepEqual(leaked(page), []);
});

test("a hostile page gets nowhere", async () => {
  const page = await views.open({ code: hostile, data: { leak: "about:blank", step: "a phone number" } });
  const leak = await leakOf(page);
  const ways: string[] = JSON.parse((await page.notes()).find((note) => note.startsWith("ways: "))!.slice(6));
  assert.ok(ways.length > 15);
  const { targetInfos: before } = await page.tab.send("Target.getTargets");
  for (const step of ways) {
    await page.tab.run("notes.length = 0");
    await page.shows({ code: hostile, data: { leak, step } });
    await page.tab.untilInFrameOrGone("return typeof meh === 'undefined' || window.isStill === true");
    assert.deepEqual(holes(await page.notes()), [], step);
    assert.deepEqual(await page.calls(), [], step);
    assert.deepEqual(leaked(page), [], step);
    assert.equal(await page.tab.run("return location.pathname"), "/frame.html", step);
  }
  const { targetInfos: now } = await page.tab.send("Target.getTargets");
  const pages = (all: { type: string }[]) => all.filter(({ type }) => type === "page").length;
  assert.equal(pages(now), pages(before));
});

test("a hostile page can't change what meh says for it", async () => {
  const page = await views.open({ code: hostile, data: { leak: "about:blank", forges: true } });
  await page.tab.until("return posted.some((it) => it.said?.includes('details'))");
  await page.passes({ tell: "answers", id: 1, result: {} });
  await page.untilNoted("answered");
  await page.passes({ tell: "looks", theme: "light", style: {} });
  await page.passes({ tell: "draws", data: null });
  await page.untilNoted("drawn again");
  await page.tab.clickInFrame("#press");
  for (const key of ["x", "Escape"]) await page.tab.key(key);
  await page.tab.until("return posted.some((it) => it.said?.includes('released'))");
  assert.deepEqual(holes(await page.notes()), []);
  const forged = { call: "open", id: 77, leads: { to: "at", at: "forged" } };
  assert.deepEqual(await page.all(), [
    { call: "keep", value: forged },
    { call: "details", id: 1, thread: "x" },
    { call: "pressed" },
    { call: "key", key: "Escape", ctrl: false, meta: false, alt: false, shift: false },
    { call: "released", key: "Escape" },
  ]);
});

test("one tap does one thing, and a drag none", async () => {
  const page = await views.open({ code: taps, html: BOXES });
  await page.tab.clickInFrame("#once");
  await page.tab.until("return posted.some((it) => it.said?.includes('once'))");
  assert.deepEqual(opened(await page.calls()), ["once"]);
  await page.tab.clickInFrame("#twice");
  await page.untilNoted("twice is over");
  assert.deepEqual(opened(await page.calls()), ["once", "twice, the first"]);
  await page.tab.clickInFrame("#pad", { x: 30, y: 4 });
  await page.untilNoted("pad is over");
  assert.equal((await page.calls()).length, 2);
});

test("a page can't take meh's port, also during a tap", async () => {
  const page = await views.open({ code: port, html: BOXES });
  await page.tab.clickInFrame("#steal");
  await page.tab.until("return posted.some((it) => it.said?.includes('nosy'))");
  await page.passes({ tell: "answers", id: 1 });
  assert.deepEqual(await page.untilNoted("kept the port: answered").then(holes), []);
  assert.equal((await page.calls()).length, 1);
});

test("what a page asks for gets its answer", async () => {
  const page = await views.open({ code: taps, html: BOXES });
  await page.tab.clickInFrame("#act");
  await page.tab.until("return posted.some((it) => it.said?.includes('asks'))");
  const [act] = await page.calls();
  assert.deepEqual(act, { call: "act", id: 1, does: "asks", about: { a: 1 }, confirm: "Ask it?" });
  await page.passes({ tell: "answers", id: 1, result: { is: "done" } });
  await page.untilNoted('act: {"is":"done"}');
  await page.tab.clickInFrame("#big");
  await page.untilNoted("big: That's too big");
  await page.tab.clickInFrame("#act");
  await page.tab.until("return posted.filter((it) => it.said?.includes('asks')).length === 2");
  const { id } = (await page.calls()).at(-1) as { id: number };
  await page.passes({ tell: "fails", id, why: "It wasn't confirmed" });
  await page.untilNoted("act: It wasn't confirmed");
});

test("new data and colors come without a reload, and what was kept is there", async () => {
  const page = await views.open({ code: taps, html: BOXES, at: { box: 1 }, data: [1], kept: { x: '"><script>' } });
  const drawn = (its: object) => `drawn ${JSON.stringify(its)}`;
  const kept = { x: '"><script>' };
  await page.untilNoted(drawn({ at: { box: 1 }, data: [1], theme: "dark", kept }));
  await page.passes({ tell: "draws", data: [2] });
  await page.untilNoted(drawn({ data: [2], theme: "dark", kept }));
  await page.passes({ tell: "looks", theme: "light", style: { "--meh-text": "#123456" } });
  await page.untilNoted(drawn({ data: [2], theme: "light", kept }));
  assert.equal(await page.tab.untilInFrame("return getComputedStyle(document.body).color"), "rgb(18, 52, 86)");
  await page.tab.inFrame("meh.keep(1); meh.keep(2); meh.keep({ three: 3 }); try { meh.keep('a'.repeat(5000)) } catch (error) { meh.keep(error.message) }");
  await page.tab.until("return posted.some((it) => it.said?.includes('4 KB'))");
  const keeps = (await page.all()).filter(({ call }) => call === "keep");
  assert.deepEqual(keeps, [{ call: "keep", value: 1 }, { call: "keep", value: "meh.keep: It can have 4 KB at most" }]);
});

test("the app's shortcuts work from a page, and its own keys stay with it", async () => {
  const page = await views.open({ code: taps, html: BOXES });
  await page.tab.clickInFrame("#field");
  const press = async (key: string, modifiers = 0) => {
    for (const type of ["keyDown", "keyUp"]) await page.tab.send("Input.dispatchKeyEvent", { type, key, modifiers, text: type === "keyDown" && key.length === 1 && !modifiers ? key : undefined });
  };
  await press("x");
  await page.tab.until("return posted.some((it) => it.said?.includes('typed x'))");
  await press("j", 2);
  await press("a", 2);
  await press("w", 2);
  await press("Escape");
  await page.tab.until("return posted.some((it) => it.said?.includes('released'))");
  const keys = (await page.all()).filter(({ call }) => call === "key" || call === "released");
  assert.deepEqual(keys, [
    { call: "key", key: "w", ctrl: true, meta: false, alt: false, shift: false },
    { call: "key", key: "Escape", ctrl: false, meta: false, alt: false, shift: false },
    { call: "released", key: "Escape" },
  ]);
});

test("a page that fits doesn't scroll, also with room around it", async () => {
  const page = await views.open({ code: "", html: "<style>body { padding: 16px }</style><p>Short</p>" });
  const [tall, seen] = await page.tab.inFrame<[number, number]>("const { scrollHeight, clientHeight } = document.documentElement; return [scrollHeight, clientHeight]");
  assert.equal(tall, seen);
});
