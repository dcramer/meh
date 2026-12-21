import assert from "node:assert/strict";
import { test } from "node:test";
import { type Tab } from "./chrome.ts";
import { calls, hostForTests } from "./host.ts";

const host = hostForTests();

const DEVICE = "01JDEVICE00000000000000002";
const message = (id: string, text: string, more: object = {}) => ({ id, at_ms: Date.now(), queued: false, starts: false, goes_back: false, busy: true, waits: null, not_sent: null, held: false, from: null, content: [{ type: "text", text }], ...more });
const send = (tab: Tab, ...sent: object[]) => tab.run(`meh.hear({ tell: "sending", messages: ${JSON.stringify(sent)} }); await new Promise(requestAnimationFrame)`);
const said = (seq: number, id: string, text: string, more: object = {}) => ({ seq, at_ms: Date.now(), kind: "user_message", id, device: DEVICE, content: [{ type: "text", text }], ...more });
const last = async (tab: Tab) => (await calls(tab)).filter(({ call }) => !["closable", "queues"].includes(call)).at(-1) as { call: string; message?: string; text?: string };
const press = (tab: Tab, title: string) => tab.run(`[...document.querySelectorAll('.tray [title="${title}"]')].find((button) => !button.hidden).click()`);
const seen = (tab: Tab, selector: string) => tab.run<string>(`await new Promise(requestAnimationFrame); const node = document.querySelector(${JSON.stringify(selector)}); return !node || node.hidden ? "" : node.innerText`);
const times = (text: string, words: string) => text.split(words).length - 1;

test("a message shows before the log has it, and only once when it does", async () => {
  const { tab, scene } = await host.open("finished");
  await send(tab, message("landed", "Now do the other one"));
  assert.match(await seen(tab, ".sending"), /Now do the other one/);
  const top = () => tab.run<number>("return [...document.querySelectorAll('.you .what')].at(-1).getBoundingClientRect().top");
  await tab.until("return parseInt(document.querySelector('.stage').style.height) < 200 && !document.getAnimations().some((a) => a.playState === 'running')");
  const was = await top();
  const seq = scene.events.length + 1;
  const event = said(seq, "landed", "Now do the other one");
  await tab.run(`meh.hear({ tell: "append", event: ${JSON.stringify(event)}, summary: ${JSON.stringify({ ...scene.summary, seq })} })`);
  assert.equal(await seen(tab, ".sending"), "");
  assert.equal(times(await seen(tab, "main"), "Now do the other one"), 1);
  assert.equal(await tab.run("return document.querySelector('.log > .turn:last-child').classList.contains('arrives')"), false);
  assert.ok(Math.abs((await top()) - was) < 2);
  assert.deepEqual(tab.errors, []);
});

test("a new thread shows its first message before it has a log", async () => {
  const { tab, scene } = await host.open("finished");
  const first = message("a", "Hello there", { starts: true });
  await tab.run(`meh.hear({ tell: "load", thread: "01JTHREAD0000000000000NEW1", summary: ${JSON.stringify({ ...scene.summary, seq: 0, pr: null })}, events: [], place: null, sending: ${JSON.stringify([first])} })`);
  assert.match(await seen(tab, "main"), /Hello there\s+Setting up its worktree\.$/);
});

test("it says it's sending only when that takes a while", async () => {
  const { tab } = await host.open("finished");
  await send(tab, message("a", "Slowly"));
  assert.doesNotMatch(await seen(tab, ".sending"), /Sending\./);
  await tab.until("return document.querySelector('.sending').innerText.includes('Sending.')");
});

test("a message that's taken away goes", async () => {
  const { tab } = await host.open("finished");
  await send(tab, message("a", "First"), message("b", "Second"));
  await send(tab, message("b", "Second"));
  const left = await seen(tab, ".sending");
  assert.match(left, /Second/);
  assert.doesNotMatch(left, /First/);
});

test("what the log already has isn't shown again, whichever comes first", async () => {
  const { tab, scene } = await host.open("finished");
  const seq = scene.events.length + 1;
  await tab.run(`meh.hear({ tell: "append", event: ${JSON.stringify(said(seq, "a", "Once only"))}, summary: ${JSON.stringify({ ...scene.summary, seq })} })`);
  await send(tab, message("a", "Once only"), message("b", "Once only", { waits: "Waiting for atlas", starts: true }));
  assert.equal(times(await seen(tab, "body"), "Once only"), 1);
});

test("while the agent works, a message on its way waits in the tray and can't be changed yet", async () => {
  const { tab } = await host.open("running");
  await send(tab, message("a", "And one more thing", { queued: true }));
  assert.match(await seen(tab, ".tray"), /And one more thing/);
  assert.equal(await seen(tab, ".sending"), "");
  assert.deepEqual(await tab.run("return [...document.querySelectorAll('.tray li:last-child :is([title=Edit], [title=Delete])')].map((b) => b.disabled)"), [true, true]);
  await send(tab);
  assert.doesNotMatch(await seen(tab, ".tray"), /And one more thing/);
});

test("a message that waits says for whom, and can be changed or deleted", async () => {
  const { tab } = await host.open("finished");
  const waiting = message("a", "Now teh tests", { busy: false, waits: "Waiting for atlas" });
  await send(tab, waiting);
  assert.equal(await seen(tab, ".sending"), "");
  assert.match(await seen(tab, ".tray"), /^Now teh tests\s+Waiting for atlas$/);
  assert.equal(await tab.run("return [...document.querySelectorAll('.tray button')].filter((b) => !b.hidden && b.className !== 'grip').map((b) => b.title).join()"), "Edit,Delete");
  await press(tab, "Edit");
  assert.deepEqual((await last(tab)).call, "beginEdit");
  await send(tab, { ...waiting, held: true });
  await tab.run("const field = document.querySelector('.tray textarea'); field.value = 'Now the tests'; field.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }))");
  const { call, message: id, text } = await last(tab);
  assert.deepEqual([call, id, text], ["editMessage", "a", "Now the tests"]);
  await send(tab, { ...waiting, content: [{ type: "text", text: "Now the tests" }] });
  await tab.run("meh.hear({ tell: 'settled', about: 'message', message: 'a', ended: 'done' })");
  assert.match(await seen(tab, ".tray"), /Now the tests/);
  await press(tab, "Delete");
  const removed = await last(tab);
  assert.deepEqual([removed.call, removed.message], ["removeMessage", "a"]);
});

test("a message that wasn't sent says why, and offers to send it", async () => {
  const { tab } = await host.open("finished");
  await send(tab, message("a", "Now the tests", { busy: false, not_sent: "There's a newer message." }));
  assert.match(await seen(tab, ".tray"), /Not sent\. There's a newer message\./);
  await press(tab, "Send");
  const sent = await last(tab);
  assert.deepEqual([sent.call, sent.message], ["sendNow", "a"]);
});

test("a thread that didn't start is changed where threads are started", async () => {
  const { tab, scene } = await host.open("finished");
  const first = message("a", "Fix the race", { busy: false, starts: true, goes_back: true, not_sent: "Linux-01 is offline." });
  await tab.run(`meh.hear({ tell: "load", thread: "01JTHREAD0000000000000NEW1", summary: ${JSON.stringify({ ...scene.summary, seq: 0, pr: null })}, events: [], place: null, sending: ${JSON.stringify([first])} })`);
  await press(tab, "Edit");
  assert.equal(await tab.run("return document.querySelectorAll('.tray textarea').length"), 0);
  const back = await last(tab);
  assert.deepEqual([back.call, back.message], ["takeBack", "a"]);
});

test("a thread that didn't start and was made elsewhere is changed where it is", async () => {
  const { tab, scene } = await host.open("finished");
  const first = message("a", "Fix the race", { busy: false, starts: true, not_sent: "Linux-01 is offline." });
  await tab.run(`meh.hear({ tell: "load", thread: "01JTHREAD0000000000000NEW1", summary: ${JSON.stringify({ ...scene.summary, seq: 0, pr: null })}, events: [], place: null, sending: ${JSON.stringify([first])} })`);
  await press(tab, "Edit");
  assert.equal(await tab.run("return document.querySelectorAll('.tray textarea').length"), 1);
});

test("a message that lands in the queue while it's open stays open", async () => {
  const { tab, scene } = await host.open("running");
  await send(tab, message("a", "And one more thing", { busy: false, waits: "Waiting for atlas" }));
  await press(tab, "Edit");
  const editing = "return document.querySelectorAll('.tray textarea').length";
  const seq = scene.events.length + 1;
  await tab.run(`meh.hear({ tell: "append", event: ${JSON.stringify(said(seq, "a", "And one more thing", { queued: true }))}, summary: ${JSON.stringify({ ...scene.summary, seq })} })`);
  await tab.run("await new Promise(requestAnimationFrame)");
  assert.equal(await tab.run(editing), 1);
  assert.equal(times(await seen(tab, ".tray"), "Waiting for atlas"), 0);
});

test("what an agent wrote says so while it waits, and can only be sent again or removed", async () => {
  const { tab } = await host.open("finished");
  const from = { thread: "01JTHREAD0000000000000PAR1", title: "Parent" };
  const words = 'From the thread "Parent", not the person:\n\nUse the small model';
  await send(tab, message("a", words, { from, busy: false, waits: "Waiting for atlas" }));
  const row = await seen(tab, ".tray li:last-child");
  assert.match(row, /Use the small model/);
  assert.match(row, /From Parent · Waiting for atlas/);
  assert.doesNotMatch(row, /not the person/);
  const shown = () => tab.run<string[]>("return [...document.querySelectorAll('.tray li:last-child .tray-actions button')].filter((b) => !b.hidden).map((b) => b.title)");
  assert.deepEqual(await shown(), ["Delete"]);
  await send(tab, message("a", words, { from, busy: false, not_sent: "It couldn't be sent." }));
  assert.deepEqual(await shown(), ["Send", "Delete"]);
  await send(tab, message("a", words, { from }));
  assert.match(await seen(tab, ".sending"), /From\s+Parent/);
  assert.deepEqual(tab.errors, []);
});
