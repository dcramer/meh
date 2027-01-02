import assert from "node:assert/strict";
import { test } from "node:test";
import type { Scene } from "../../dev/scenes.ts";
import type { Block, Data } from "../../src/proto.ts";
import type { Tab } from "./chrome.ts";
import { HURRIES, cardRects, frame, hostForTests, isLive, said } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

const caption = (tab: Tab, at = 0) => tab.run<string>(`return document.querySelectorAll("figcaption")[${at}].innerText.trim().replace(/\\s+/g, " ")`);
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
    assert.deepEqual([await said(tab, "bringMedia"), await said(tab, "app")], [[], []]);
    const before = await cardRects(tab);
    await tab.run(press(0));
    await tab.run(`const { file } = posted.findLast((said) => said.call === "bringMedia"); meh.hear({ tell: "media", file, comes: { is: "coming", part: 0.3, words: "4 of 13 MB" } }); ${frame}`);
    assert.equal(await caption(tab), "sensor-hub.kicad_pcb 4 of 13 MB");
    assert.deepEqual(await cardRects(tab), before);
    await tab.run(`const { file } = posted.findLast((said) => said.call === "bringMedia"); meh.hear({ tell: "media", file, comes: { is: "here" } })`);
    await tab.until(isLive);
    await tab.run(atRest);
    assert.equal(await tab.inFrame("return came"), "ArrayBuffer");
    assert.equal(await tab.inFrame("return document.querySelectorAll('nav button').length"), 3);
    assert.deepEqual(await cardRects(tab), before);
    assert.deepEqual(await said(tab, "app"), [], "nobody else is asked for the file");
    assert.deepEqual(tab.errors, []);
  });
}

test("a page that knows nothing of meh gets its file as MCP Apps has it", async () => {
  const { tab } = await host.open("boards", { height: 1600 });
  await tab.run(`${atRest} ${press(0)}`);
  await tab.until(isLive);
  await tab.until("return document.querySelectorAll('iframe').length === 2");
  assert.equal(await caption(tab), "standard.kicad_pcb From Kicad");
  assert.deepEqual(await said(tab, "app"), []);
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
  assert.equal(await tab.run("return document.querySelectorAll('.opens-viewer')[1].title"), "View in 3D");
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
    assert.equal(await caption(tab), "sensor-hub.kicad_pcb No response. Try again");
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
  await tab.run("const { send } = XMLHttpRequest.prototype; const opened = new Promise((open) => (window.opens = open)); XMLHttpRequest.prototype.send = function (...given) { opened.then(() => send.apply(this, given)); }");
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

const file = (name: string, mime: string, words: string): Block => ({ type: "resource", uri: `file:///repo/${name}`, mime, data: { text: words } });

test("a phone opens every card it can draw full screen, and not a file it can only save", async () => {
  const content: Block[] = [
    file("notes.md", "text/markdown", "# Notes"),
    file("refresh.log", "text/plain", "ok"),
    file("bench.csv", "text/csv", "host,p50\natlas,1.02\n"),
    file("fix.diff", "text/x-diff", "@@ -1 +1 @@\n-a\n+b"),
    file("hosts.json", "application/json", '{"ok":true}'),
    file("load.json", "application/vnd.meh.chart+json", '{"type":"bar","labels":["1"],"series":[{"name":"p50","values":[1]}]}'),
    file("page.html", "text/html", "<p>hi"),
    { type: "structured", value: { ok: true } },
    { type: "resource", uri: "file:///repo/build.zip", mime: "application/zip", data: { base64: "UEs=" } },
  ];
  const { tab } = await host.open("board", { platform: "mobile", width: 360, height: 1200, edit: (scene) => {
    scene.events = scene.events.flatMap((event): Scene["events"] => (event.kind !== "shown" ? [event] : event.content[0]!.type === "app" ? [{ ...event, content }] : []));
  } });
  await tab.run(atRest);
  assert.equal(await tab.run("return document.querySelectorAll('.card').length"), content.length);
  await tab.run("document.querySelectorAll('.card-open').forEach((button) => button.click())");
  const opened = (await said(tab, "openPanel")).map((call) => call.call === "openPanel" && [call.name, call.detail.split("/")[1]]);
  assert.deepEqual(opened, content.slice(0, -1).map((_, index) => ["attachment", `${index}`]));
  assert.deepEqual(tab.errors, []);
});

const byName = (name: string) => `[...document.querySelectorAll(".card, .card-button")].find((card) => card.querySelector(".name")?.textContent === ${JSON.stringify(name)})`;

for (const platform of ["desktop", "mobile"] as const) {
  test(`every card starts with the same row on ${platform}`, async () => {
    const { tab } = await host.open("cards", { platform, width: platform === "mobile" ? 390 : 760, height: 6000 });
    await tab.run(atRest);
    const heads = await tab.run<{ name: string; height: number; mark: number; name_at: number; actions: string[]; last: string }[]>(`
      return [...document.querySelectorAll(".card-head, .card-button:not(.artifact-card)")].map((head) => {
        const { height } = head.getBoundingClientRect();
        const { left } = head.closest(".card, .card-button").getBoundingClientRect();
        const at = (part) => Math.round(head.querySelector(part).getBoundingClientRect().left - left);
        const first = head.matches(".card-head") ? head.parentElement.firstElementChild === head : true;
        return {
          name: head.querySelector(".name").textContent, height: first ? Math.round(height) : 0, mark: at(".mark"), name_at: at(".name"),
          actions: [...head.querySelectorAll(".actions button")].map((button) => button.getAttribute("aria-label").split(" ")[0]),
          last: head.lastElementChild.tagName.toLowerCase(),
        };
      })`);
    assert.ok(heads.length >= 10);
    const [{ mark, name_at, height }] = heads as [(typeof heads)[0]];
    for (const head of heads) {
      assert.deepEqual([head.mark, head.name_at], [mark, name_at], head.name);
      assert.ok(Math.abs(head.height - height) <= 2, `${head.name} is ${head.height}, not ${height}`);
      assert.ok(["", "Copy", "Save", "Copy Save"].includes(head.actions.join(" ")), `${head.name}: ${head.actions}`);
    }
    await tab.run(`${byName("connector-servers-spec.md")}.querySelector(".card-open").click()`);
    await tab.run(`${byName("connector-servers-spec.md")}.querySelector(".card-open").dispatchEvent(new MouseEvent("click", { bubbles: true, ctrlKey: true }))`);
    const opened = (await said(tab, "openPanel")).map((call) => call.call === "openPanel" && !!call.inTab);
    assert.deepEqual(opened, [false, platform === "desktop"]);
    assert.deepEqual(tab.errors, []);
  });
}

test("a long document folds in the thread, opens without moving what's above, and stays open when it's drawn again", async () => {
  const { tab } = await host.open("cards", { width: 760, height: 900 });
  await tab.run(atRest);
  const spec = byName("connector-servers-spec.md");
  const lays = () => tab.run<{ height: number; label: string; scrolls: boolean; isFolded: boolean }>(`
    const clip = ${spec}.querySelector(".card-clip"), button = ${spec}.querySelector(".card-fold");
    return { height: clip.clientHeight, label: button.hidden ? "" : button.textContent, scrolls: clip.scrollHeight > clip.clientHeight && getComputedStyle(clip).overflowY !== "hidden", isFolded: clip.matches(".is-folded") }`);
  const before = await lays();
  assert.deepEqual(before, { height: 260, label: "Show all", scrolls: false, isFolded: true });
  await tab.run(`${spec}.scrollIntoView({ block: "center" }); ${atRest}`);
  const top = () => tab.run<number>(`return Math.round(${spec}.getBoundingClientRect().top)`);
  const at = await top();
  await tab.run(`${spec}.querySelector(".card-fold").click(); ${atRest}`);
  const open = await lays();
  assert.equal(open.label, "Show less");
  assert.ok(open.height > 320, `${open.height}`);
  assert.equal(await top(), at);
  for (const view of ["summary", "transcript"]) await tab.run(`meh.hear({ tell: "viewMode", view: "${view}" }); ${atRest}`);
  assert.equal((await lays()).label, "Show less", "it's still open once it's drawn again");
  await tab.run(`${spec}.querySelector(".card-fold").scrollIntoView({ block: "center" }); ${atRest}`);
  const buttonAt = () => tab.run<number>(`return Math.round(${spec}.querySelector(".card-fold").getBoundingClientRect().top)`);
  const less = await buttonAt();
  await tab.run(`${spec}.querySelector(".card-fold").click(); ${atRest}`);
  assert.deepEqual(await lays(), before);
  assert.equal(await buttonAt(), less, "what was pressed stays under the pointer");
  assert.equal(await tab.run(`return ${byName("bench.csv")}.querySelector(".card-fold").hidden`), true, "a short one has nothing to unfold");
  assert.deepEqual(tab.errors, []);
});

test("search and the keyboard open what a card folds away", async () => {
  const words = `${"A line that says nothing much.\n\n".repeat(30)}The refresh token is shared.\n\n\`\`\`rust\nlet tok = 1;\ntok.save();\n\`\`\``;
  const open = () => host.open("board", { width: 760, height: 900, edit: (scene) => {
    scene.events = scene.events.flatMap((event): Scene["events"] => (event.kind !== "shown" ? [event] : event.content[0]!.type === "app" ? [{ ...event, content: [{ type: "resource", uri: "file:///repo/long.md", mime: "text/markdown", data: { text: words } }] }] : []));
  } });
  const isFolded = `return document.querySelector(".card-clip").matches(".is-folded")`;
  const { tab: found, scene } = await open();
  await found.run(atRest);
  assert.equal(await found.run(isFolded), true);
  const { seq } = scene.events.find((event) => event.kind === "shown")!;
  for (const view of ["summary", "transcript"]) await found.run(`meh.hear({ tell: "viewMode", view: "${view}" });`);
  await found.run(`meh.hear({ tell: "find", seq: ${seq}, words: ["refresh", "token"] }); ${atRest}`);
  assert.equal(await found.run(isFolded), false);
  const { tab: typed } = await open();
  await typed.send("Emulation.setFocusEmulationEnabled", { enabled: true });
  await typed.run(atRest);
  await typed.run(`document.querySelector(".card-clip .code-wrap").focus({ focusVisible: true }); ${atRest}`);
  assert.equal(await typed.run(isFolded), false);
});

test("a long file says it's only its first lines, and that note is no line of it", async () => {
  const lines = (count: number) => Array.from({ length: count }, (_, i) => `line ${i + 1}`).join("\n") + "\n";
  const file = (name: string, mime: string, text: string): Block => ({ type: "resource", uri: `file:///repo/${name}`, mime, data: { text } });
  const { tab } = await host.open("board", { width: 760, height: 900, edit: (scene) => {
    const content = [file("200.log", "text/plain", lines(200)), file("201.log", "text/plain", lines(201)), file("201.diff", "text/x-diff", lines(201)), file("blank-last.diff", "text/x-diff", `${lines(200)}\n`)];
    scene.events = scene.events.flatMap((event): Scene["events"] => (event.kind !== "shown" ? [event] : event.content[0]!.type === "app" ? [{ ...event, content }] : []));
  } });
  await tab.run(atRest);
  const cut = await tab.run<[string | null, string][]>(`return [...document.querySelectorAll(".card .code")].map((code) => [code.dataset.cut ?? null, code.textContent.trim().slice(-8)])`);
  const note = "These are the first 200 lines.";
  assert.deepEqual(cut, [[null, "line 200"], [note, "line 200"], [note, "line 200"], [note, "line 200"]]);
});

test("a card's name has room on a narrow phone, also in your own message", async () => {
  const { tab } = await host.open("board", { platform: "mobile", width: 280, height: 2000, edit: (scene) => {
    const pasted: Block = { type: "resource", uri: "file:///pasted.txt", mime: "text/plain", data: { text: "one\ntwo" } };
    scene.events = scene.events.map((event): Scene["events"][number] => (event.kind === "user_message" ? { ...event, content: [...event.content, pasted] } : event));
  } });
  await tab.run(atRest);
  const shown = await tab.run<[string, number][]>(`return [...document.querySelectorAll(".card .name, .card .by:not(.is-kind)")].filter((part) => part.checkVisibility()).map((part) => [part.textContent, Math.min(part.scrollWidth, 60) - part.clientWidth])`);
  assert.ok(shown.some(([name]) => name === "pasted.txt"));
  assert.deepEqual(shown.filter(([, missing]) => missing > 1), []);
});

test("what you open inside a card stays open, and where it is", async () => {
  const code = Array.from({ length: 60 }, (_, i) => `let line_${i + 1} = ${i + 1};`).join("\n");
  const points = Array.from({ length: 36 }, (_, i) => i + 1);
  const content: Block[] = [
    { type: "resource", uri: "file:///repo/long.md", mime: "text/markdown", data: { text: `\`\`\`rust\n${code}\n\`\`\`\n\n${"More to read.\n\n".repeat(30)}` } },
    { type: "resource", uri: "file:///repo/load.json", mime: "application/vnd.meh.chart+json", data: { text: JSON.stringify({ type: "line", labels: points.map(String), series: [{ name: "p50", values: points }] }) } },
  ];
  const { tab } = await host.open("board", { width: 760, height: 900, edit: (scene) => {
    scene.events = scene.events.flatMap((event): Scene["events"] => (event.kind !== "shown" ? [event] : event.content[0]!.type === "app" ? [{ ...event, content }] : []));
  } });
  await tab.run(atRest);
  const inner = ".card .codebox > .card-fold";
  await tab.run(`document.querySelector(".card > .card-fold").click(); document.querySelector("${inner}").click(); ${atRest}`);
  for (const view of ["summary", "transcript"]) await tab.run(`meh.hear({ tell: "viewMode", view: "${view}" }); ${atRest}`);
  const label = () => tab.run<string>(`return document.querySelector("${inner}").textContent`);
  assert.equal(await label(), "Show less");
  const at = () => tab.run<number>(`return Math.round(document.querySelector("${inner}").getBoundingClientRect().top)`);
  await tab.run(`document.querySelector("${inner}").scrollIntoView({ block: "center" }); ${atRest}`);
  const before = await at();
  await tab.run(`document.querySelector("${inner}").click(); ${atRest}`);
  assert.deepEqual([await label(), await at()], ["Show all 60 lines", before]);
  const chart = `document.querySelector(".chart").closest(".card")`;
  await tab.run(`[...${chart}.querySelectorAll("button")].find((button) => button.textContent === "Show numbers").click(); ${atRest}`);
  assert.deepEqual(await tab.run(`return [${chart}.querySelector(".card-clip").matches(".is-folded"), ${chart}.querySelector(".card-fold").textContent]`), [false, "Show less"]);
});
