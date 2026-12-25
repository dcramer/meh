import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { NOW } from "./host.ts";
import { type Page, viewsForTests } from "./view-host.ts";

type Work = { thread: string; below?: string; parts: { id: string }[] };
type Pretend = { of: string; threads: { items: Work[]; omitted: number }; details: Record<string, unknown> };
type Place = { id: string; left: number; top: number; width: number; height: number };
type View = { x: number; y: number; zoom: number };

const PRETEND_NOW = 1_700_000_000_000;
const views = viewsForTests();
const kept = await readFile(new URL("../../../../crates/meh-extensions/pages.json", import.meta.url), "utf8");
const endsNow = (_: string, it: unknown) => (typeof it === "number" && it > PRETEND_NOW / 2 ? it - PRETEND_NOW + NOW : it);
const all: { name: string; html: string; code: string; pages: Pretend[] }[] = JSON.parse(kept, endsNow);
const { html, code, pages } = all.find(({ name }) => name === "graph")!;
const { threads, details } = pages.find(({ of }) => of === "panel")!;
const [MAIN, API, PAGE] = threads.items.map(({ thread }) => thread) as [string, string, string];

const [MINUTE, PADDING] = [60_000, 8];
const STATES = ["quiet", "working", "failed", "needs_you", "later", "unread"];
const work = (index: number, below?: number) => {
  const from_ms = NOW - (200 - index) * MINUTE;
  const state = index % 7 ? "quiet" : STATES[(index / 7) % STATES.length]!;
  const parts = Array.from({ length: index % 9 }, (_, at) => ({
    id: `${at}`, title: `Step ${at}`, state: state === "working" && at === (index % 9) - 1 ? "going" : "done", from_ms, to_ms: from_ms + MINUTE,
    did: [{ kind: "edit", many: 1 }], files: at % 2 ? [{ path: `src/${at}.ts`, added: at, removed: 1 }] : [], helpers: [],
  }));
  return {
    thread: `t${index}`, ...(below === undefined ? {} : { below: `t${below}` }), title: `Thread ${index}`, state, waits: [], pull_requests: [],
    ...(state === "needs_you" ? { needs: "answer", question: { text: "Which of them?", choices: ["This", "That"] } } : {}),
    ...(index % 2 ? { answer: "It's in, and its tests pass." } : {}), from_ms, to_ms: from_ms + 2 * MINUTE, spans: [], parts,
  };
};

const TWO_FRAMES = "for (let left = 2; left; left -= 1) await new Promise(requestAnimationFrame)";
const isDrawn = "return document.querySelector('.box') && !document.querySelector('#time').hidden";
const opens = async (its: { items: Work[]; omitted: number } = threads, options = {}) => {
  const page = await views.open({ code, html, threads: its }, options);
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
const box = (id: string) => `.box[data-id="${id}"]`;
const told = (page: Page) => page.tab.inFrame<string>(`const it = document.querySelector("#details"); return it.hidden ? "" : it.innerText`);
const goesToWhatRuns = (page: Page) => page.tab.clickInFrame('[aria-label^="Go to what runs"]');

test("what came of a thread is beside it, nothing is on top of another, and only what's near is drawn", async () => {
  const many = Array.from({ length: 120 }, (_, index) => work(index, index % 11 ? Math.floor(index / 4) : undefined));
  const inACircle = [work(200, 201), work(201, 200)];
  const items = [...many, ...inACircle];
  const page = await opens({ items, omitted: 0 });
  const total = items.reduce((sum, it) => sum + 1 + it.parts.length, 0);
  assert.ok(total > 500);
  assert.ok((await boxes(page)).length < total / 3);
  await goesToWhatRuns(page);
  await page.tab.key("0");
  await page.tab.untilInFrame(`return document.querySelectorAll(".box").length === ${total}`);
  const places = await boxes(page);
  const at = new Map(places.map((it) => [it.id, it]));
  for (const { thread, below, parts } of many) {
    const own = at.get(thread)!;
    const from = own.left + own.width;
    for (const { id } of parts) assert.ok(at.get(`${thread}/${id}`)!.left > from, `${thread}/${id}`);
    const above = at.get(below ?? "");
    if (above) assert.ok(own.left > above.left + above.width, thread);
  }
  const areApart = (one: Place, other: Place) =>
    one.left + one.width <= other.left || other.left + other.width <= one.left || one.top + one.height <= other.top || other.top + other.height <= one.top;
  places.forEach((one, index) => places.slice(index + 1).forEach((other) => assert.ok(areApart(one, other), `${one.id} and ${other.id}`)));
  assert.deepEqual(page.tab.errors, []);
});

test("a tap shows more of a box, Escape closes it, and it leads to its thread", async () => {
  const page = await opens();
  await page.tab.clickInFrame(box(PAGE));
  await page.tab.until("return posted.some((it) => it.said?.includes('details'))");
  assert.deepEqual(await page.calls(), [{ call: "details", id: 1, thread: PAGE }]);
  assert.match(await told(page), /Cart page\s+Needs you/);
  await page.passes({ tell: "answers", id: 1, result: details[PAGE] });
  await page.tab.untilInFrame("return document.querySelector('#details .bubble')?.innerText === 'Build the page with the cart in it.'");
  await page.tab.key("Escape");
  await page.tab.untilInFrame("return document.querySelector('#details').hidden");
  assert.deepEqual((await page.all()).filter(({ call }) => call === "key"), []);
  await page.tab.clickInFrame(box(API));
  await page.tab.untilInFrame("return !document.querySelector('#details').hidden");
  await page.tab.clickInFrame('[aria-label="Open the thread"]');
  await page.tab.until("return posted.some((it) => it.said?.includes('\"open\"'))");
  assert.deepEqual((await page.calls()).at(-1), { call: "open", id: 3, leads: { to: "thread", thread: API } });
});

test("a drag moves it and opens nothing", async () => {
  const page = await opens();
  const { x, y, zoom } = await view(page);
  await page.tab.clickInFrame(box(API), { x: 60, y: -40 });
  await untilAt(page, { x: x + 60, y: y - 40, zoom });
  assert.equal(await told(page), "");
  assert.deepEqual(await page.calls(), []);
});

test("two fingers zoom it, and what's between them stays there", async () => {
  const page = await opens(threads, { isTouched: true });
  const { x, y, zoom } = await view(page);
  const [middle, top] = [{ x: 400 - PADDING, y: 20 }, -280];
  await page.tab.fingersInFrame("iframe", [{ x: -200, y: top }, { x: 200, y: top }], [{ x: -100, y: top }, { x: 100, y: top }]);
  await untilAt(page, { x: middle.x + (x - middle.x) / 2, y: middle.y + (y - middle.y) / 2, zoom: zoom / 2 });
  assert.equal(await told(page), "");
});

test("keys move it, and one goes back to what runs", async () => {
  const page = await opens();
  const first = await view(page);
  await goesToWhatRuns(page);
  await page.tab.key("ArrowLeft");
  await page.tab.key("ArrowUp");
  await untilAt(page, { x: first.x + 80, y: first.y + 80, zoom: first.zoom });
  await page.tab.key("-");
  await page.tab.untilInFrame(`${VIEW}; return Math.abs(a - ${first.zoom / 1.3}) < 0.001`);
  await page.tab.key("j");
  await untilAt(page, first);
});

test("it can show only what runs, and how things were earlier", async () => {
  const page = await opens();
  await page.tab.clickInFrame('[aria-label="Only what runs"]');
  await page.tab.untilInFrame(`return !document.querySelector('${box(`${API}/1`)}')`);
  const ids = (await boxes(page)).map(({ id }) => id);
  assert.deepEqual(new Set(ids), new Set([MAIN, API, `${API}/2`, `${API}/h1`, PAGE]));
  await page.tab.clickInFrame('[aria-label="Only what runs"]');
  await page.tab.clickInFrame("#time");
  await page.tab.untilInFrame("return document.querySelector('#time').getAttribute('aria-valuenow') === '50'");
  await page.tab.untilInFrame(`return document.querySelector('${box(`${API}/1`)}') && !document.querySelector('${box(`${API}/2`)}')`);
  await page.tab.key("j");
  await page.tab.untilInFrame(`return document.querySelector('#time').getAttribute('aria-valuetext') === "Now" && document.querySelector('${box(`${API}/2`)}')`);
});

test("what somebody looks at stays there when there's news, and when the page comes back", async () => {
  const page = await opens();
  await page.tab.clickInFrame(box(API));
  await page.tab.until("return posted.some((it) => it.said?.includes('\"picked\"'))");
  const near = await view(page);
  await page.tab.clickInFrame(box(API), { x: -30, y: -30 });
  await untilAt(page, { ...near, x: near.x - 30, y: near.y - 30 });
  const seen = `const r = document.querySelector('${box(API)}')?.getBoundingClientRect()`;
  const { x, y } = await page.tab.inFrame<View>(`${seen}; return { x: r.x, y: r.y }`);
  const news = [threads.items[0]!, { ...work(9), below: MAIN, from_ms: NOW - 100 * MINUTE }, ...threads.items.slice(1)];
  await page.passes({ tell: "draws", data: null, threads: { items: news, omitted: 0 } });
  const isThere = `${seen}; return r && document.querySelector('${box("t9")}') && Math.hypot(r.x - ${x}, r.y - ${y}) < 1`;
  await page.tab.untilInFrame(isThere);
  const now = await view(page);
  await page.tab.until(`return posted.some((it) => it.said?.startsWith("{") && Math.abs(JSON.parse(it.said).value?.view?.x - ${now.x}) < 0.1)`);
  const keeps = (await page.all()).filter((it) => it.call === "keep");
  await page.shows({ code, html, threads: { items: news, omitted: 0 }, kept: keeps.at(-1)!.value });
  await page.tab.untilInFrame(isThere);
  assert.match(await told(page), /Cart API/);
});
