import assert from "node:assert/strict";
import { test } from "node:test";
import type { Scene } from "../../dev/scenes.ts";
import type { Block, Data } from "../../src/proto.ts";
import type { Tab } from "./chrome.ts";
import { HURRIES, frame, hostForTests } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

const all = ".viewed, .stage, figcaption, .actions, .prose";
const places = (tab: Tab) => tab.run<object[]>(`return [...document.querySelectorAll(${JSON.stringify(all)})].map((node) => node.getBoundingClientRect().toJSON())`);
const isLive = "return !!document.querySelector('.viewed.live iframe')";
const caption = (tab: Tab, at = 0) => tab.run<string>(`return document.querySelectorAll("figcaption")[${at}].innerText.trim().replace(/\\s+/g, " ")`);
const calls = (tab: Tab, call: string) => tab.run<object[]>(`return posted.filter((said) => said.call === ${JSON.stringify(call)})`);
const press = (at: number) => `document.querySelectorAll(".opens-viewer")[${at}].click();`;

function shows(scene: Scene, change: (block: Extract<Block, { type: "app" }>) => void) {
  for (const event of scene.events) if (event.kind === "shown") for (const block of event.content) if (block.type === "app") change(block);
}

for (const platform of ["desktop", "mobile"] as const) {
  test(`an extension's card waits for a press, and nothing moves on ${platform}`, async () => {
    const { tab } = await host.open("board", { platform, width: platform === "mobile" ? 360 : 1000, height: 1200 });
    await tab.run(`window.brings = () => {}; ${atRest}`);
    assert.equal(await caption(tab), "sensor-hub.kicad_pcb From Kicad");
    assert.equal(await tab.run("return document.querySelector('.opens-viewer').title"), "Interact");
    assert.deepEqual([await calls(tab, "bringMedia"), await calls(tab, "app")], [[], []]);
    const before = await places(tab);
    await tab.run(press(0));
    await tab.run(`const { file } = posted.findLast((said) => said.call === "bringMedia"); meh.hear({ tell: "media", file, comes: { is: "coming", part: 0.3, words: "4 of 13 MB" } }); ${frame}`);
    assert.equal(await caption(tab), "sensor-hub.kicad_pcb 4 of 13 MB");
    assert.deepEqual(await places(tab), before);
    await tab.run(`const { file } = posted.findLast((said) => said.call === "bringMedia"); meh.hear({ tell: "media", file, comes: { is: "here" } })`);
    await tab.until(isLive);
    await tab.run(atRest);
    assert.equal(await tab.inFrame("return came"), "ArrayBuffer");
    assert.equal(await tab.inFrame("return document.querySelectorAll('nav button').length"), 3);
    assert.deepEqual(await places(tab), before);
    assert.deepEqual(await calls(tab, "app"), [], "nobody else is asked for the file");
    assert.deepEqual(tab.errors, []);
  });
}

test("a page that knows nothing of meh gets its file as MCP Apps has it", async () => {
  const { tab } = await host.open("boards", { height: 1600 });
  await tab.run(`${atRest} ${press(0)}`);
  await tab.until(isLive);
  await tab.until("return document.querySelectorAll('iframe').length === 2");
  assert.equal(await caption(tab), "standard.kicad_pcb From Kicad");
  assert.deepEqual(await calls(tab, "app"), []);
});

test("the guide's page gets its file and says that it has drawn", async () => {
  const guides = `{
    const { set } = Object.getOwnPropertyDescriptor(HTMLIFrameElement.prototype, "src");
    Object.defineProperty(HTMLIFrameElement.prototype, "src", { set(from) { set.call(this, new URL("/guide", from).href) } });
  }`;
  const layers: Data = { base64: btoa('["Front", "Back"]') };
  const { tab } = await host.open("board", { before: guides, height: 1200, edit: (scene) => shows(scene, ({ card }) => (card!.drawn!.data = layers)) });
  await tab.run(`${atRest} ${press(0)}`);
  await tab.until(isLive);
  assert.equal(await tab.inFrame("return document.querySelector('main').textContent"), "Layers: Front, Back");
});

test("without a preview a page starts by itself, and a model with one waits", async () => {
  const { tab } = await host.open("boards", { height: 1600 });
  await tab.run(atRest);
  await tab.until("return document.querySelector('.frame:not(.viewed) iframe')");
  assert.equal(await tab.run("return document.querySelectorAll('.viewed iframe').length"), 0);
  assert.equal(await tab.run("return document.querySelectorAll('.opens-viewer')[1].title"), "Turn in 3D");
  assert.equal(await caption(tab, 2), "pawn.blend From Blender");
  await tab.run(press(1));
  await tab.until(isLive);
});

for (const [when, page] of [["never answers", "<p>hi"], ["never draws", null]] as const) {
  test(`a page that ${when} gives its place back`, async () => {
    const { tab } = await host.open("board", { before: HURRIES, height: 1200, width: 360, platform: "mobile", edit: (scene) => shows(scene, (block) => (block.card!.drawn = undefined)) });
    if (page) await tab.run(`const { set } = Object.getOwnPropertyDescriptor(HTMLIFrameElement.prototype, "src"); Object.defineProperty(HTMLIFrameElement.prototype, "src", { set() { set.call(this, "about:blank") } })`);
    await tab.run(`${atRest} ${press(0)}`);
    await tab.until("return document.querySelector('.media-line .link')");
    assert.equal(await caption(tab), "sensor-hub.kicad_pcb No answer. Try again");
    assert.equal(await tab.run("const line = document.querySelector('.media-line > span'); return line.scrollWidth <= line.clientWidth"), true);
    assert.equal(await tab.run("return document.querySelectorAll('.viewed iframe').length"), 0);
  });
}

test("a card is cleared once its file is, and not if only its preview or original is", async () => {
  const without = (part: "preview" | "drawn" | "original") => (scene: Scene) =>
    shows(scene, ({ card }) => (card![part] = { ...card![part]!, data: { blob: { id: `cleared-${part}`, bytes: 9_000 } } } as never));
  for (const part of ["preview", "original"] as const) {
    const { tab } = await host.open("board", { height: 1200, edit: without(part) });
    await tab.run(atRest);
    assert.equal(await tab.run("return document.querySelectorAll('.gone').length"), 0, part);
    await tab.run(press(0));
    await tab.until(isLive);
  }
  const { tab } = await host.open("board", { height: 1200, edit: without("drawn") });
  await tab.run(`${atRest} ${press(0)}`);
  await tab.until("return document.querySelector('.gone')");
  assert.equal(await tab.run("return document.querySelector('.gone').textContent"), "sensor-hub.kicad_pcb expired");
});

test("only what has a file can be saved", async () => {
  const { tab } = await host.open("board", { height: 1200, edit: (scene) => shows(scene, ({ card }) => { card!.original = card!.drawn = undefined; }) });
  await tab.run(atRest);
  assert.deepEqual(await tab.run("return [...document.querySelectorAll('[title^=Save], [aria-label^=Save]')].map((node) => node.title || node.ariaLabel)"), ["Save Parts for the hub"]);
});

test("trying again takes away that there was no answer", async () => {
  const answersLater = `${HURRIES} {
    const { set } = Object.getOwnPropertyDescriptor(HTMLIFrameElement.prototype, "src");
    Object.defineProperty(HTMLIFrameElement.prototype, "src", { set(from) { set.call(this, window.hurries ? "about:blank" : from) } });
  }`;
  const inline: Data = { base64: btoa('{"Copper":"<g></g>"}') };
  const { tab } = await host.open("board", { before: answersLater, height: 1200, edit: (scene) => shows(scene, ({ card }) => (card!.drawn!.data = inline)) });
  await tab.run(`${atRest} ${press(0)}`);
  await tab.until("return document.querySelector('.media-line .link')");
  await tab.run("window.hurries = false; document.querySelector('.media-line .link').click()");
  await tab.until(isLive);
  assert.equal(await caption(tab), "sensor-hub.kicad_pcb From Kicad");
});

test("a card that was pressed goes on loading while it's out of sight for a moment", async () => {
  const looks = `window.IntersectionObserver = class {
    constructor(act) { this.act = act; (window.sees ??= []).push((isIntersecting) => this.all.length && act(this.all.map((target) => ({ target, isIntersecting })))); }
    all = [];
    observe(target) { this.all.push(target); queueMicrotask(() => this.act([{ target, isIntersecting: true }])); }
    unobserve(target) { this.all = this.all.filter((one) => one !== target); }
    disconnect() { this.all = []; }
  };`;
  const page: Data = { blob: { id: "page", bytes: 20_000 } };
  const { tab } = await host.open("board", { before: looks, height: 1200, edit: (scene) => shows(scene, (block) => (block.html = page)) });
  const comes = `const { file } = posted.findLast((said) => said.call === "bringMedia"); meh.hear({ tell: "media", file, comes: { is: "here" } });`;
  await tab.run(`window.brings = () => {}; ${atRest} ${press(0)}`);
  await tab.run(`window.sees.forEach((see) => see(false)); ${comes}`);
  await tab.until("return posted.filter((said) => said.call === 'bringMedia').length === 2");
  await tab.run(`window.sees.forEach((see) => see(true)); ${comes}`);
  await tab.until(isLive);
});

test("a page can't fill the queue that every card reads from", async () => {
  let uri = "";
  const { tab } = await host.open("board", { height: 1200, edit: (scene) => shows(scene, ({ card }) => (uri = card!.drawn!.uri)) });
  await tab.run(`${atRest} ${press(0)}`);
  await tab.until(isLive);
  await tab.run("const real = window.fetch; const opened = new Promise((open) => (window.opens = open)); window.fetch = (...given) => opened.then(() => real(...given))");
  await tab.inFrame(`
    window.said = { errors: 0, files: 0 };
    addEventListener("message", ({ data }) => { if (data.id >= 1000) window.said[data.error ? "errors" : "files"]++; });
    for (let id = 1000; id < 1020; id++) parent.postMessage({ jsonrpc: "2.0", id, method: "resources/read", params: { uri: ${JSON.stringify(uri)} } }, "*");
  `);
  await tab.untilInFrame("return window.said.errors === 12");
  await tab.run("window.opens()");
  await tab.untilInFrame("return window.said.files === 8");
});

test("a picture on a card goes by the card's name", async () => {
  const picture: Block = { type: "resource", uri: "board://files/123.png", mime: "image/gif", data: { base64: "R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7" }, card: { name: "Front elevation" } };
  const { tab } = await host.open("board", { height: 1200, edit: (scene) => {
    const { events } = scene;
    const only = events.find((event) => event.kind === "shown");
    scene.events = events.filter((event) => event === only || event.kind !== "shown").map((event) => (event === only ? { ...event, content: [picture] } : event)) as Scene["events"];
  } });
  await tab.run(atRest);
  assert.equal(await tab.run("return document.querySelector('.gallery figcaption').innerText.trim()"), "Front elevation from Kicad");
});

const runsPages = false;
const note = "This can't run here. Open it on another device.";

test("where no page can run, a small note says so", async () => {
  const { tab } = await host.open("shownPages", { runsPages });
  await tab.run(atRest);
  assert.equal(await tab.run("return document.querySelector('.frame .still').innerText"), note);
  assert.ok((await tab.run<number>("return document.querySelector('.frame .stage').clientHeight")) < 60);
  assert.equal(await tab.run("return document.querySelectorAll('iframe').length"), 0);
});

test("where no page can run, an extension's card keeps its preview, and a model still opens", async () => {
  const board = await host.open("board", { runsPages, height: 1200 });
  await board.tab.run(`${atRest} ${press(0)}`);
  assert.equal(await caption(board.tab), `sensor-hub.kicad_pcb ${note}`);
  assert.equal(await board.tab.run("return document.querySelectorAll('iframe').length"), 0);
  const models = await host.open("models", { runsPages, height: 1200 });
  await models.tab.run(`${atRest} ${press(0)}`);
  await models.tab.until(isLive);
});

test("where no page can run, all of the note fits in a narrow panel", async () => {
  const { tab, scene } = await host.open("board", { runsPages, width: 300 });
  const shown = scene.events.flatMap((event) => (event.kind === "shown" ? [event] : []))[0]!;
  const only = { tell: "only", thread: scene.thread, hasExpired: false, at: { seq: shown.seq, index: 0 }, block: shown.content[0] };
  await tab.run(`meh.hear(${JSON.stringify(only)}); ${atRest}`);
  const { left, right, bottom } = await tab.run<DOMRect>("return document.querySelector('.viewer-line .note').getBoundingClientRect().toJSON()");
  assert.ok(left >= 0 && right <= 300 && bottom <= 900, JSON.stringify({ left, right, bottom }));
  assert.equal(await tab.run("return document.querySelectorAll('iframe').length"), 0);
});
