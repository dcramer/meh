import assert from "node:assert/strict";
import { test } from "node:test";
import type { Posted } from "../../src/bridge.ts";
import type { Block, Comes, Event } from "../../src/proto.ts";
import type { Tab } from "./chrome.ts";
import { NOW, frame, hostForTests } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

const NOTES = `{
  window.fetched = [];
  let go;
  window.waits = new Promise((done) => (go = done));
  window.goes = go;
  const { open, send } = XMLHttpRequest.prototype;
  XMLHttpRequest.prototype.open = function (how, from) {
    fetched.push(String(from));
    return open.call(this, how, from);
  };
  XMLHttpRequest.prototype.send = async function () {
    if (window.holds) await waits;
    send.call(this);
  };
}`;
const HOLDS = `${NOTES} window.holds = true;`;
const KEEPS = "window.brings = () => {};";

const said = <C extends string>(tab: Tab, call: C) =>
  tab.run<Extract<Posted, { call: C }>[]>(`return posted.filter((said) => said.call === ${JSON.stringify(call)})`);
const comes = (tab: Tab, comes: Comes) =>
  tab.run(`const { file } = posted.findLast((said) => said.call === "bringMedia"); meh.hear({ tell: "media", file, comes: ${JSON.stringify(comes)} }); ${frame}`);
const places = (tab: Tab, nodes: string) => tab.run<object[]>(`return [...document.querySelectorAll(${JSON.stringify(nodes)})].map((node) => node.getBoundingClientRect().toJSON())`);
const line = (tab: Tab) => tab.run<string>("return document.querySelector('.viewer-line').textContent");
const originals = (tab: Tab) => tab.run<string[]>("return [...document.images].map((image) => image.src).filter((src) => src.includes('/blob/'))");

const withBlurs = ({ events }: { events: Event[] }) => {
  for (const event of events) {
    if (!("content" in event)) continue;
    for (const block of event.content) if (block.type === "image") block.thumbhash = "3OcRJYB4d3h/iIeHeEh3eIhw+j2w";
  }
};

async function opened(name = "noPreview", before = KEEPS) {
  const { tab, scene } = await host.open(name, { before: "", height: 760 });
  await tab.run(`${atRest} ${before} document.querySelector(".tile").click(); ${atRest}`);
  return { tab, scene };
}

test("the blur is there with the words, and nothing moves when the picture comes", async () => {
  const { tab } = await host.open("gallery", { before: HOLDS, edit: withBlurs, height: 3000 });
  await tab.run(frame);
  const all = ".gallery, .tile, .prose, figcaption";
  const [tiles, blurs] = await tab.run<[number, number]>("return ['.tile', '.tile .blur'].map((one) => document.querySelectorAll(one).length)");
  assert.equal(blurs, tiles);
  const before = await places(tab, all);
  await tab.run(`goes(); ${atRest}`);
  assert.equal(await tab.run("return document.querySelectorAll('.tile .blur').length"), 0);
  assert.equal(await tab.run("return document.querySelectorAll('.tile img').length"), tiles);
  assert.deepEqual(await places(tab, all), before);
  assert.deepEqual(tab.errors, []);
});

test("nobody downloads an original they didn't open", async () => {
  const { tab } = await host.open("gallery", { before: NOTES, height: 3000 });
  await tab.run(atRest);
  const asked = await tab.run<string[]>("return fetched.filter((from) => /blob|preview/.test(from))");
  assert.ok(asked.length > 0 && asked.every((from) => from.startsWith("/preview/")), asked.join());
  assert.equal(new Set(asked).size, asked.length, "each is asked for once");
  assert.deepEqual(await originals(tab), []);
  assert.deepEqual(await said(tab, "bringMedia"), []);
  await tab.run(`document.querySelector(".several .tile").click(); ${atRest}`);
  assert.equal((await said(tab, "bringMedia")).length, 1);
  assert.equal((await originals(tab)).length, 1, "nor those beside it");
});

test("a picture from an older message is shown whole once its shape is known", async () => {
  const { tab } = await host.open("finished", { edit: ({ events }) => {
    const picture: Block = { type: "image", mime: "image/svg+xml", name: "burst.svg", data: { blob: { id: "blob-chart", bytes: 48_000 } } };
    events.push({ seq: events.length + 1, at_ms: NOW, kind: "shown", by: "show", content: [picture] });
  } });
  await tab.run(atRest);
  const [{ width, height }] = (await places(tab, ".tiles.one .tile")) as [DOMRect];
  assert.ok(Math.abs(width / height - 640 / 260) < 0.05, `${width} × ${height}`);
});

test("a preview that's here is shown without a blur", async () => {
  const { tab, scene } = await host.open("gallery", {
    before: `${NOTES} new MutationObserver(() => { if (document.querySelector(".tile .blur")) window.wasBlurred = true; }).observe(document, { childList: true, subtree: true });`,
    edit: withBlurs,
    picturesHere: [0, 1, 2, 3, 4, 5, 6, 7].map((i) => `blob-screen-${i}`),
  });
  assert.ok(scene.events.length);
  await tab.run(atRest);
  assert.equal(await tab.run("return window.wasBlurred ?? false"), false);
  const drawn = await said(tab, "mediaDrawn");
  assert.ok(drawn.length > 0 && drawn.every(({ wasHere }) => wasHere));
});

test("a picture without a preview says how big it is", async () => {
  const { tab } = await host.open("noPreview");
  await tab.run(atRest);
  assert.deepEqual(await tab.run("return [...document.querySelectorAll('.tile')].map((tile) => tile.textContent)"), ["18 MB", "18 MB", "18 MB"]);
  assert.equal(await tab.run("return document.querySelectorAll('.tile .blur').length"), 3);
});

test("an opened picture says how much of it came, and becomes the original in its place", async () => {
  const { tab } = await opened();
  assert.equal(await line(tab), "", "nothing's said until something is on its way");
  const shape = ".viewer-cell:not([inert]) .pic, .viewer-stage, .viewer-line, .viewer-strip";
  const before = await places(tab, shape);
  await comes(tab, { is: "coming", part: 1 / 3, words: "6 of 18 MB" });
  assert.equal(await line(tab), "6 of 18 MB");
  assert.equal(await tab.run("return document.querySelector('.viewer [role=progressbar]').getAttribute('aria-valuenow')"), "33");
  assert.deepEqual(await places(tab, shape), before);
  await tab.key("+");
  await tab.run(atRest);
  const zoomed = await places(tab, shape);
  await comes(tab, { is: "here" });
  await tab.run(atRest);
  assert.equal(await line(tab), "");
  assert.equal((await originals(tab)).length, 1);
  assert.deepEqual(await places(tab, shape), zoomed, "you're still where you were");
  assert.equal((await said(tab, "leaveMedia")).length, 1);
  assert.deepEqual(tab.errors, []);
});

test("one that stalls or fails can be tried again", async () => {
  const { tab } = await opened();
  await comes(tab, { is: "stalled", part: 1 / 3, words: "6 of 18 MB" });
  assert.equal(await line(tab), "Stalled at 6 of 18 MB. Try again");
  await tab.mouse(".viewer-line .link");
  const asked = await said(tab, "bringMedia");
  assert.deepEqual(asked.map(({ again }) => again), [false, true]);
  await comes(tab, { is: "failed" });
  assert.match(await line(tab), /^Couldn't load this\. Try again$/);
  await tab.mouse(".viewer-line .link");
  await comes(tab, { is: "here" });
  await tab.run(atRest);
  assert.equal(await line(tab), "");
});

test("another picture and closing leave the one that was on its way", async () => {
  const { tab } = await opened();
  await comes(tab, { is: "coming", part: 1 / 3, words: "6 of 18 MB" });
  const [first] = await said(tab, "bringMedia");
  await tab.key("ArrowRight");
  await tab.run(atRest);
  const [, second] = await said(tab, "bringMedia");
  assert.notEqual(second!.file, first!.file);
  assert.equal(await line(tab), "");
  await tab.run(`meh.hear({ tell: "media", file: ${JSON.stringify(first!.file)}, comes: { is: "coming", part: 0.5, words: "9 of 18 MB" } }); ${frame}`);
  assert.equal(await line(tab), "", "that's about the one before");
  await tab.key("Escape");
  await tab.run(atRest);
  assert.deepEqual((await said(tab, "leaveMedia")).map(({ file }) => file), [first!.file, second!.file]);
});
