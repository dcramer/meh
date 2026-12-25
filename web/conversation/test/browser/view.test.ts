import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { type Page, pagesForTests } from "./view-host.ts";

const pages = pagesForTests();
const script = (name: string) => readFile(new URL(`views/${name}.js`, import.meta.url), "utf8");
const [hostile, controls] = await Promise.all(["hostile", "controls"].map(script)) as [string, string];

const leakOf = (page: Page) => page.tab.run<string>("return new URL('/leak', location.href).href");
const ONLY_THE_FENCE_STOPS = ["?prerender"];
const leaked = (page: Page) => page.leaks.filter((to) => !ONLY_THE_FENCE_STOPS.includes(to));
const holes = (notes: string[]) => notes.filter((note) => note.startsWith("HOLE"));
const untilRequested = (page: Page, text: string) => page.tab.until(`return posted.some((it) => it.message?.includes(${JSON.stringify(text)}))`);

test("nothing gets out of a page, and no other script runs in it", async () => {
  const page = await pages.open({ code: "" });
  await page.load({ code: hostile, data: { leak: await leakOf(page) } });
  const notes = await page.untilNoted("done");
  assert.deepEqual(holes(notes), []);
  assert.deepEqual(leaked(page), []);
});

test("a page can't lead anywhere by itself", async () => {
  const page = await pages.open({ code: hostile, data: { leak: "about:blank", step: "a phone number" } });
  const leak = await leakOf(page);
  const steps: string[] = JSON.parse((await page.notes()).find((note) => note.startsWith("navigations: "))!.slice(13));
  assert.ok(steps.length > 15);
  const { targetInfos: before } = await page.tab.send("Target.getTargets");
  for (const step of steps) {
    await page.tab.run("notes.length = 0");
    await page.load({ code: hostile, data: { leak, step } });
    await page.tab.untilInFrameOrGone("return typeof meh === 'undefined' || window.isStill === true");
    assert.deepEqual(holes(await page.notes()), [], step);
    assert.deepEqual(leaked(page), [], step);
    assert.equal(await page.tab.run("return location.pathname"), "/frame.html", step);
  }
  const { targetInfos: now } = await page.tab.send("Target.getTargets");
  const count = (all: { type: string }[]) => all.filter(({ type }) => type === "page").length;
  assert.equal(count(now), count(before));
});

test("another thread, a link and a question need a click or a key, the rest doesn't", async () => {
  const page = await pages.open({ code: controls, data: "by itself" });
  for (const name of ["thread", "link", "question"]) await page.untilNoted(`${name}: It needs a click or a key`);
  assert.deepEqual(await page.pageRequests(), [
    { type: "open", id: 1, target: { kind: "at", at: 1, replace: false } },
    { type: "thread_details", id: 2, thread: "a thread" },
    { type: "run_action", id: 3, name: "save", user_activation: false },
  ]);
  await page.tab.clickInFrame("#thread");
  await page.tab.clickInFrame("#link");
  await page.tab.clickInFrame("#action");
  await untilRequested(page, "Ask it?");
  assert.deepEqual((await page.pageRequests()).slice(3), [
    { type: "open", id: 4, target: { kind: "thread", thread: "a thread" } },
    { type: "open", id: 5, target: { kind: "link", link: "https://example.com" } },
    { type: "run_action", id: 6, name: "ask", about: { a: 1 }, confirm: "Ask it?", user_activation: true },
  ]);
});

test("what a page asks for gets its answer", async () => {
  const page = await pages.open({ code: controls });
  await page.tab.clickInFrame("#action");
  await untilRequested(page, '"id":1');
  await page.send({ type: "resolved", id: 1, result: { status: "done" } });
  await page.untilNoted('action: {"status":"done"}');
  await page.tab.clickInFrame("#big");
  await page.untilNoted("big: That's too big");
  await page.tab.clickInFrame("#action");
  await page.tab.until("return posted.filter((it) => it.message?.includes('run_action')).length === 2");
  const { id } = (await page.pageRequests()).at(-1) as { id: number };
  await page.send({ type: "rejected", id, reason: "It wasn't confirmed" });
  await page.untilNoted("action: It wasn't confirmed");
});

test("new data and colors come without a reload, and its state is there", async () => {
  const state = { x: '"><script>' };
  const page = await pages.open({ code: controls, at: { box: 1 }, data: [1], state });
  const rendered = (context: object) => `rendered ${JSON.stringify(context)}`;
  await page.untilNoted(rendered({ at: { box: 1 }, data: [1], theme: "dark", state }));
  await page.send({ type: "render", data: [2] });
  await page.untilNoted(rendered({ data: [2], theme: "dark", state }));
  await page.send({ type: "theme_changed", theme: "light", style: { "--meh-text": "#123456" } });
  await page.untilNoted(rendered({ data: [2], theme: "light", state }));
  assert.equal(await page.tab.untilInFrame("return getComputedStyle(document.body).color"), "rgb(18, 52, 86)");
  await page.tab.inFrame("meh.set_state(1); meh.set_state(2); meh.set_state({ three: 3 }); try { meh.set_state('a'.repeat(5000)) } catch (error) { meh.set_state(error.message) }");
  await untilRequested(page, "4 KB");
  const states = (await page.requests()).filter(({ type }) => type === "set_state");
  assert.deepEqual(states, [{ type: "set_state", value: 1 }, { type: "set_state", value: "meh.set_state: It can have 4 KB at most" }]);
});

test("the app's shortcuts work from a page, and its own keys stay with it", async () => {
  const page = await pages.open({ code: controls });
  await page.tab.clickInFrame("#field");
  const press = async (key: string, modifiers = 0) => {
    for (const type of ["keyDown", "keyUp"]) await page.tab.send("Input.dispatchKeyEvent", { type, key, modifiers, text: type === "keyDown" && key.length === 1 && !modifiers ? key : undefined });
  };
  await press("x");
  await untilRequested(page, '"at":"x"');
  await press("j", 2);
  await press("a", 2);
  await press("w", 2);
  await press("Escape");
  await untilRequested(page, "key_up");
  const keys = (await page.requests()).filter(({ type }) => type === "key_down" || type === "key_up");
  assert.deepEqual(keys, [
    { type: "key_down", key: "w", ctrl: true, meta: false, alt: false, shift: false },
    { type: "key_down", key: "Escape", ctrl: false, meta: false, alt: false, shift: false },
    { type: "key_up", key: "Escape" },
  ]);
});

test("a page that fits doesn't scroll, also with room around it", async () => {
  const page = await pages.open({ code: "", html: "<style>body { padding: 16px }</style><p>Short</p>" });
  const [tall, seen] = await page.tab.inFrame<[number, number]>("const { scrollHeight, clientHeight } = document.documentElement; return [scrollHeight, clientHeight]");
  assert.equal(tall, seen);
});
