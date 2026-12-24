import assert from "node:assert/strict";
import { test } from "node:test";
import type { Posted } from "../../src/bridge.ts";
import type { Scene } from "../../dev/scenes.ts";
import type { Block, Comes } from "../../src/proto.ts";
import type { Tab } from "./chrome.ts";
import { HURRIES, frame, hostForTests } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

const NOTES = `{
  window.fetched = [];
  const { open } = XMLHttpRequest.prototype;
  XMLHttpRequest.prototype.open = function (how, from) {
    fetched.push(String(from).split("/")[1]);
    return open.call(this, how, from);
  };
  const got = HTMLCanvasElement.prototype.getContext;
  HTMLCanvasElement.prototype.getContext = function (kind, options) { return got.call(this, kind, { ...options, preserveDrawingBuffer: true }) };
}`;
const PRESS = `document.querySelector(".opens-viewer").click();`;
const all = ".viewed, .stage, figcaption, .actions, .prose";
const places = (tab: Tab) => tab.run<object[]>(`return [...document.querySelectorAll(${JSON.stringify(all)})].map((node) => node.getBoundingClientRect().toJSON())`);
const said = <C extends string>(tab: Tab, call: C) =>
  tab.run<Extract<Posted, { call: C }>[]>(`return posted.filter((said) => said.call === ${JSON.stringify(call)})`);
const comes = (tab: Tab, comes: Comes) =>
  tab.run(`const { file } = posted.findLast((said) => said.call === "bringMedia"); meh.hear({ tell: "media", file, comes: ${JSON.stringify(comes)} }); ${frame}`);
const line = (tab: Tab) => tab.run<string>("return document.querySelector('.media-line').textContent");
const isLive = "return !!document.querySelector('.viewed.live iframe')";

for (const platform of ["desktop", "mobile"] as const) {
  test(`a model is a still until it's pressed, and nothing moves on ${platform}`, async () => {
    const { tab } = await host.open("models", { before: NOTES, platform, width: platform === "mobile" ? 360 : 1000, height: 1200 });
    await tab.run(`window.brings = () => {}; ${atRest}`);
    assert.deepEqual(await tab.run("return fetched"), ["preview", "preview"]);
    assert.deepEqual(await said(tab, "bringMedia"), []);
    const before = await places(tab);
    await tab.run(PRESS);
    const [asked] = await said(tab, "bringMedia");
    assert.match(asked!.file, /^\/light\//);
    await comes(tab, { is: "coming", part: 0.3, words: "4 of 13 MB" });
    assert.equal(await line(tab), "4 of 13 MB");
    assert.deepEqual(await places(tab), before);
    await comes(tab, { is: "stalled", part: 0.3, words: "4 of 13 MB" });
    assert.equal(await line(tab), "Stalled at 4 of 13 MB. Try again");
    assert.deepEqual(await places(tab), before);
    await tab.run(`document.querySelector(".media-line .link").click(); ${frame}`);
    assert.deepEqual((await said(tab, "bringMedia")).map(({ again }) => again), [false, true]);
    await comes(tab, { is: "here" });
    await tab.until(isLive);
    await tab.run(atRest);
    assert.equal(await line(tab), "");
    assert.deepEqual(await places(tab), before);
    assert.equal(await tab.run("return document.querySelectorAll('.viewed.live').length"), 1, "the other stays a still");
    assert.deepEqual(tab.errors, []);
  });
}

test("one that's scrolled away is a still again", async () => {
  const { tab } = await host.open("models", { before: NOTES, height: 380 });
  await tab.run(`${atRest} document.querySelector(".opens-viewer").scrollIntoView({ block: "center" }); ${PRESS}`);
  await tab.until(isLive);
  await tab.run("const all = document.querySelector('.scroll'); document.querySelector('.log').style.paddingBottom = '3000px'; all.scrollTop = all.scrollHeight");
  await tab.until("return !document.querySelector('.viewed iframe')");
  assert.equal(await tab.run("return document.querySelector('.opens-viewer').hidden"), false);
});

test("a model that was cleared says so once it's pressed", async () => {
  const { tab } = await host.open("models", { before: NOTES, height: 1200 });
  await tab.run(`${atRest} window.brings = ({ file }) => meh.hear({ tell: "media", file, comes: { is: "cleared" } }); ${PRESS}`);
  await tab.until("return document.querySelector('.gone')");
  assert.equal(await tab.run("return document.querySelector('.gone').textContent"), "pawn.glb cleared");
});

test("the still is what the viewer shows first", async () => {
  const { tab } = await host.open("models", { before: NOTES, height: 1200 });
  await tab.run(atRest);
  const covers = (from: string) => `
    const small = document.createElement("canvas");
    small.width = small.height = 80;
    const on = small.getContext("2d");
    const of = document.querySelector(${JSON.stringify(from)});
    const [wide, tall] = [of.naturalWidth || of.width, of.naturalHeight || of.height];
    on.drawImage(of, (wide - tall) / 2, 0, tall, tall, 0, 0, 80, 80);
    const { data } = on.getImageData(0, 0, 80, 80);
    return Array.from({ length: 6400 }, (_, i) => data[i * 4 + 3] > 127);`;
  const still = await tab.run<boolean[]>(covers(".viewed .pic img:last-child"));
  await tab.run(PRESS);
  await tab.until(isLive);
  const live = await tab.inFrame<boolean[]>(covers("canvas"));
  const either = still.filter((one, i) => one || live[i]).length;
  const both = still.filter((one, i) => one && live[i]).length;
  assert.ok(either > 800 && both / either > 0.97, `${both} of ${either}`);
});

test("one that stalls is tried again for everywhere that it's shown", async () => {
  const same = (scene: Scene) => {
    const [first, second] = scene.events.flatMap((event) => (event.kind === "shown" ? event.content : []));
    Object.assign(second!, first);
  };
  const { tab } = await host.open("models", { before: NOTES, height: 1200, edit: same });
  await tab.run(`window.brings = () => {}; ${atRest} document.querySelectorAll(".opens-viewer").forEach((button) => button.click()); ${frame}`);
  assert.equal((await said(tab, "bringMedia")).length, 1);
  await comes(tab, { is: "stalled", part: 0.3, words: "4 of 13 MB" });
  await tab.run(`document.querySelector(".media-line .link").click(); ${frame}`);
  assert.deepEqual((await said(tab, "bringMedia")).map(({ again }) => again), [false, true]);
  await comes(tab, { is: "coming", part: 0.5, words: "6 of 13 MB" });
  assert.deepEqual(await tab.run("return [...document.querySelectorAll('.media-line')].map((line) => line.textContent)"), ["6 of 13 MB", "6 of 13 MB"]);
});

test("a viewer that doesn't answer can be tried again", async () => {
  const breaks = `{
    const { get, set } = Object.getOwnPropertyDescriptor(HTMLIFrameElement.prototype, "src");
    Object.defineProperty(HTMLIFrameElement.prototype, "src", { get, set(from) { set.call(this, "about:blank") } });
  }`;
  const { tab } = await host.open("models", { before: NOTES + breaks + HURRIES, height: 1200 });
  await tab.run(`${atRest} ${PRESS}`);
  await tab.until("return document.querySelector('.media-line .link')");
  assert.equal(await line(tab), "No answer. Try again");
  assert.equal(await tab.run("return document.querySelectorAll('.viewed iframe').length"), 0);
  assert.equal((await said(tab, "leaveMedia")).length, 1, "it holds up nothing else");
});

test("one that can't be read can be tried again", async () => {
  const { tab } = await host.open("models", { before: `${NOTES} {
    const { open } = XMLHttpRequest.prototype;
    XMLHttpRequest.prototype.open = function (how, from) { return open.call(this, how, String(from).includes("/light/") && !window.isBack ? "/away-now" : from) };
  }`, height: 1200 });
  await tab.run(`${atRest} ${PRESS}`);
  await tab.until("return document.querySelector('.media-line .link')");
  assert.equal(await tab.run("return document.querySelectorAll('.viewed iframe').length"), 0);
  await tab.run("window.isBack = true; document.querySelector('.media-line .link').click()");
  await tab.until(isLive);
});

test("one that's back in view as it says goodbye starts again", async () => {
  const { tab } = await host.open("models", { before: NOTES, height: 1200 });
  await tab.run(`${atRest} ${PRESS}`);
  await tab.until(isLive);
  await tab.run("window.first = document.querySelector('.viewed iframe')");
  await tab.inFrame("parent.postMessage({ jsonrpc: '2.0', id: 'teardown', result: {} }, '*')");
  await tab.until("return document.querySelector('.viewed.live iframe') && document.querySelector('.viewed iframe') !== first");
});

test("one that's scrolled away while it's read stays a still", async () => {
  const { tab } = await host.open("models", { before: NOTES, height: 1200 });
  await tab.run(`window.brings = () => {}; ${atRest}
    const { send } = XMLHttpRequest.prototype;
    XMLHttpRequest.prototype.send = function () { window.reads = () => send.call(this) };
    ${PRESS}`);
  await comes(tab, { is: "here" });
  await tab.until("return window.reads");
  await tab.run("const all = document.querySelector('.scroll'); document.querySelector('.log').style.paddingBottom = '3000px'; all.scrollTop = all.scrollHeight");
  await tab.until("return posted.some((said) => said.call === 'leaveMedia')");
  await tab.run(`window.reads(); ${atRest}`);
  assert.equal(await tab.run("return document.querySelectorAll('.viewed iframe').length"), 0);
});

test("a still that couldn't come is asked for once it can", async () => {
  const { tab } = await host.open("models", { before: `${NOTES} {
    const { open } = XMLHttpRequest.prototype;
    XMLHttpRequest.prototype.open = function (how, from) { return open.call(this, how, window.isBack ? from : "/away-now") };
  }`, height: 1200 });
  await tab.run(atRest);
  const stills = "return document.querySelectorAll('.viewed .pic img').length";
  const before = await tab.run<number>(stills);
  await tab.run(`window.isBack = true; meh.hear({ tell: "computer", name: "atlas", isOffline: false }); ${atRest}`);
  assert.ok((await tab.run<number>(stills)) > before);
});

test("a sound that's on its way is left with its thread", async () => {
  const sound: Block = { type: "audio", mime: "audio/mpeg", data: { blob: { id: "blob-sound", bytes: 9_000_000 } } };
  const heard = (scene: Scene) => scene.events.forEach((event) => event.kind === "shown" && (event.content = [sound]));
  const { tab, scene } = await host.open("models", { before: NOTES, height: 1200, edit: heard });
  await tab.run(`window.brings = () => {}; ${atRest}`);
  await tab.until("return posted.some((said) => said.call === 'bringMedia')");
  const loads = (events: unknown) => `meh.hear({ tell: "load", thread: ${JSON.stringify(scene.thread)}, summary: ${JSON.stringify(scene.summary)}, events: ${JSON.stringify(events)}, place: null, sending: [], picturesHere: [] });`;
  await tab.run(`${loads([])} ${atRest}`);
  assert.equal((await said(tab, "leaveMedia")).length, 1);
  await tab.run(`${loads(scene.events)} ${atRest}`);
  await tab.until("return posted.filter((said) => said.call === 'bringMedia').length === 2");
});
