import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { NOW } from "./host.ts";
import { type Page, pagesForTests } from "./view-host.ts";

type Activity = { thread: string; parent?: string; groups: { id: string }[] };
type SamplePage = { place: string; threads: { items: Activity[]; omitted: number }; details: Record<string, unknown> };
type Place = { id: string; left: number; top: number; width: number; height: number };
type Point = { x: number; y: number };
type View = Point & { zoom: number };

const SAMPLE_NOW = 1_700_000_000_000;
const testPages = pagesForTests();
const samples = await readFile(new URL("../../../../crates/meh-extensions/pages.json", import.meta.url), "utf8");
const shiftTime = (_: string, it: unknown) => (typeof it === "number" && it > SAMPLE_NOW / 2 ? it - SAMPLE_NOW + NOW : it);
const all: { name: string; html: string; code: string; pages: SamplePage[] }[] = JSON.parse(samples, shiftTime);
const { html, code, pages } = all.find(({ name }) => name === "graph")!;
const { threads, details } = pages.find(({ place }) => place === "panel")!;
const [MAIN, API, PAGE] = threads.items.map(({ thread }) => thread) as [string, string, string];

const [MINUTE, PADDING] = [60_000, 8];
const STATES = ["quiet", "working", "failed", "needs_you", "later", "unread"];
const activity = (index: number, parent?: number) => {
  const started_ms = NOW - (200 - index) * MINUTE;
  const state = index % 7 ? "quiet" : STATES[(index / 7) % STATES.length]!;
  const groups = Array.from({ length: index % 9 }, (_, at) => ({
    id: `${at}`, title: `Step ${at}`, state: state === "working" && at === (index % 9) - 1 ? "running" : "done", started_ms, ended_ms: started_ms + MINUTE,
    step_counts: [{ kind: "edit", count: 1 }], files: at % 2 ? [{ path: `src/${at}.ts`, added: at, removed: 1 }] : [], subagents: [],
  }));
  return {
    thread: `t${index}`, ...(parent === undefined ? {} : { parent: `t${parent}` }), title: `Thread ${index}`, state, waiting_on: [], pull_requests: [],
    ...(state === "needs_you" ? { needs: "answer", question: { text: "Which of them?", choices: ["This", "That"] } } : {}),
    ...(index % 2 ? { answer: "It's in, and its tests pass." } : {}), started_ms, ended_ms: started_ms + 2 * MINUTE, intervals: [], groups,
  };
};

const TWO_FRAMES = "for (let left = 2; left; left -= 1) await new Promise(requestAnimationFrame)";
const isDrawn = "return document.querySelector('.box') && !document.querySelector('#time').hidden";
const open = async (its: { items: Activity[]; omitted: number } = threads, options = {}) => {
  const page = await testPages.open({ code, html, threads: its }, options);
  await page.tab.untilInFrame(isDrawn);
  await page.tab.inFrame(TWO_FRAMES);
  return page;
};
const boxes = (page: Page) =>
  page.tab.inFrame<Place[]>(`return [...document.querySelectorAll(".box")].map((it) => {
    const [left, top = 0] = it.style.translate.split(" ").map(parseFloat);
    return { id: it.dataset.id, left, top, width: it.offsetWidth, height: it.offsetHeight };
  })`);
const VIEW = `const { a, e, f } = new DOMMatrix(document.querySelector("#world").style.transform)`;
const view = (page: Page) => page.tab.inFrame<View>(`${VIEW}; return { x: e, y: f, zoom: a }`);
const untilAt = (page: Page, { x, y, zoom }: View) =>
  page.tab.untilInFrame(`${VIEW}; return Math.hypot(e - ${x}, f - ${y}) < 1 && Math.abs(a - ${zoom}) < 0.001`);
const savedState = async (page: Page, { x, y }: Point) => {
  await page.tab.until(`return posted.some((it) => {
    const view = it.message?.startsWith("{") && JSON.parse(it.message).value?.view;
    return view && Math.hypot(view.x - ${x}, view.y - ${y}) < 0.1;
  })`);
  return (await page.requests()).filter((it) => it.type === "set_state").at(-1)!.value;
};
const box = (id: string) => `.box[data-id="${id}"]`;
const detailsText = (page: Page) => page.tab.inFrame<string>(`const it = document.querySelector("#details"); return it.hidden ? "" : it.innerText`);
const goToRunning = (page: Page) => page.tab.clickInFrame('[aria-label^="Go to active threads"]');

test("what came of a thread is beside it, nothing is on top of another, and only what's near is drawn", async () => {
  const many = Array.from({ length: 120 }, (_, index) => activity(index, index % 11 ? Math.floor(index / 4) : undefined));
  const inACycle = [activity(200, 201), activity(201, 200)];
  const items = [...many, ...inACycle];
  const page = await open({ items, omitted: 0 });
  const total = items.reduce((sum, it) => sum + 1 + it.groups.length, 0);
  assert.ok(total > 500);
  assert.ok((await boxes(page)).length < total / 3);
  await goToRunning(page);
  await page.tab.key("0");
  await page.tab.untilInFrame(`return document.querySelectorAll(".box").length === ${total}`);
  const places = await boxes(page);
  const at = new Map(places.map((it) => [it.id, it]));
  for (const { thread, parent, groups } of many) {
    const own = at.get(thread)!;
    const from = own.left + own.width;
    for (const { id } of groups) {
      const its = at.get(`${thread}/${id}`)!;
      assert.ok(its.left > from, `${JSON.stringify(its)} is beside ${JSON.stringify(own)}`);
    }
    const above = at.get(parent ?? "");
    if (above) assert.ok(own.left > above.left + above.width, thread);
  }
  const areApart = (one: Place, other: Place) =>
    one.left + one.width <= other.left || other.left + other.width <= one.left || one.top + one.height <= other.top || other.top + other.height <= one.top;
  places.forEach((one, index) => places.slice(index + 1).forEach((other) => assert.ok(areApart(one, other), `${one.id} and ${other.id}`)));
  assert.deepEqual(page.tab.errors, []);
});

test("a tap shows more of a box, Escape closes it, and it leads to its thread", async () => {
  const page = await open();
  await page.tab.clickInFrame(box(PAGE));
  await page.tab.until("return posted.some((it) => it.message?.includes('thread_details'))");
  assert.deepEqual(await page.pageRequests(), [{ type: "thread_details", id: 1, thread: PAGE }]);
  assert.match(await detailsText(page), /Cart page\s+Needs you/);
  await page.send({ type: "resolved", id: 1, result: details[PAGE] });
  await page.tab.untilInFrame("return document.querySelector('#details .bubble')?.innerText === 'Build the page with the cart in it.'");
  await page.tab.key("Escape");
  await page.tab.untilInFrame("return document.querySelector('#details').hidden");
  assert.deepEqual((await page.requests()).filter(({ type }) => type === "key_down"), []);
  await page.tab.clickInFrame(box(API));
  await page.tab.untilInFrame("return !document.querySelector('#details').hidden");
  await page.tab.clickInFrame('[aria-label="Open the thread"]');
  await page.tab.until("return posted.some((it) => it.message?.includes('\"open\"'))");
  assert.deepEqual((await page.pageRequests()).at(-1), { type: "open", id: 3, target: { kind: "thread", thread: API } });
});

test("a drag moves it and opens nothing", async () => {
  const page = await open();
  const { x, y, zoom } = await view(page);
  await page.tab.clickInFrame(box(API), { x: 60, y: -40 });
  await untilAt(page, { x: x + 60, y: y - 40, zoom });
  assert.equal(await detailsText(page), "");
  assert.deepEqual(await page.pageRequests(), []);
});

test("two fingers zoom it, and what's between them stays there", async () => {
  const page = await open(threads, { isTouched: true });
  const { x, y, zoom } = await view(page);
  const [middle, top] = [{ x: 400 - PADDING, y: 20 }, -280];
  await page.tab.fingersInFrame("iframe", [{ x: -200, y: top }, { x: 200, y: top }], [{ x: -100, y: top }, { x: 100, y: top }]);
  await untilAt(page, { x: middle.x + (x - middle.x) / 2, y: middle.y + (y - middle.y) / 2, zoom: zoom / 2 });
  assert.equal(await detailsText(page), "");
});

test("keys move it, and one goes back to what runs", async () => {
  const page = await open();
  const first = await view(page);
  await goToRunning(page);
  await page.tab.key("ArrowLeft");
  await page.tab.key("ArrowUp");
  await untilAt(page, { x: first.x + 80, y: first.y + 80, zoom: first.zoom });
  await page.tab.key("-");
  await page.tab.untilInFrame(`${VIEW}; return Math.abs(a - ${first.zoom / 1.3}) < 0.001`);
  await page.tab.key("j");
  await untilAt(page, first);
});

test("it can show only what runs, and how things were earlier", async () => {
  const page = await open();
  await page.tab.clickInFrame('[aria-label="Only active threads"]');
  await page.tab.untilInFrame(`return !document.querySelector('${box(`${API}/1`)}')`);
  const ids = (await boxes(page)).map(({ id }) => id);
  assert.deepEqual(new Set(ids), new Set([MAIN, API, `${API}/2`, `${API}/h1`, PAGE]));
  await page.tab.clickInFrame('[aria-label="Only active threads"]');
  await page.tab.clickInFrame("#time");
  await page.tab.untilInFrame("return document.querySelector('#time').getAttribute('aria-valuenow') === '50'");
  await page.tab.untilInFrame(`return document.querySelector('${box(`${API}/1`)}') && !document.querySelector('${box(`${API}/2`)}')`);
  await page.tab.key("j");
  await page.tab.untilInFrame(`return document.querySelector('#time').getAttribute('aria-valuetext') === "Now" && document.querySelector('${box(`${API}/2`)}')`);
});

test("what somebody looks at stays there when there's news, and when the page comes back", async () => {
  const page = await open();
  await page.tab.clickInFrame(box(API));
  await page.tab.until("return posted.some((it) => it.message?.includes('\"selected\"'))");
  const near = await view(page);
  await page.tab.clickInFrame(box(API), { x: -30, y: -30 });
  await untilAt(page, { ...near, x: near.x - 30, y: near.y - 30 });
  const seen = `const r = document.querySelector('${box(API)}')?.getBoundingClientRect()`;
  const { x, y } = await page.tab.inFrame<View>(`${seen}; return { x: r.x, y: r.y }`);
  const news = [threads.items[0]!, { ...activity(9), parent: MAIN, started_ms: NOW - 100 * MINUTE }, ...threads.items.slice(1)];
  await page.send({ type: "render", data: null, threads: { items: news, omitted: 0 } });
  const isThere = `${seen}; return r && document.querySelector('${box("t9")}') && Math.hypot(r.x - ${x}, r.y - ${y}) < 1`;
  await page.tab.untilInFrame(isThere);
  const state = await savedState(page, await view(page));
  await page.load({ code, html, threads: { items: news, omitted: 0 }, state });
  await page.tab.untilInFrame(isThere);
  assert.match(await detailsText(page), /Cart API/);
});

test("a picked box that was dragged under its details is still there when the page comes back", async () => {
  const page = await open(threads, { width: 400, height: 700 });
  await page.tab.clickInFrame(box(PAGE));
  await page.tab.until("return posted.some((it) => it.message?.includes('\"selected\"'))");
  const { x, y, zoom } = await view(page);
  const dragged = { x, y: y + 60, zoom };
  await page.tab.clickInFrame(box(PAGE), { x: 0, y: 60 });
  await untilAt(page, dragged);
  const state = await savedState(page, dragged);
  await page.load({ code, html, threads, state });
  await page.tab.untilInFrame(isDrawn);
  await page.tab.inFrame(TWO_FRAMES);
  const back = await view(page);
  assert.ok(Math.hypot(back.x - dragged.x, back.y - dragged.y) < 1, `${back.y} isn't ${dragged.y}`);
});

test("a picked box stays in view when the page gets smaller", async () => {
  const page = await open(threads, { width: 400, height: 700 });
  await page.tab.clickInFrame(box(PAGE));
  await page.tab.until("return posted.some((it) => it.message?.includes('\"selected\"'))");
  await page.tab.size(400, 560);
  await page.tab.untilInFrame(`const r = document.querySelector('${box(PAGE)}')?.getBoundingClientRect(); return innerHeight === 560 && r.bottom <= document.querySelector("#details").getBoundingClientRect().top`);
});
