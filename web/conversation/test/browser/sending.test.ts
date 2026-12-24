import assert from "node:assert/strict";
import { test } from "node:test";
import { type Tab } from "./chrome.ts";
import { NOW, calls, hostForTests } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

const DEVICE = "01JDEVICE00000000000000002";
const message = (id: string, text: string, more: object = {}) => ({ id, at_ms: NOW, queued: false, starts: false, goes_back: false, busy: true, waits_for: null, handed_to: null, is_only_here: false, not_sent: null, held: false, from: null, content: [{ type: "text", text }], ...more });
const send = (tab: Tab, ...sent: object[]) => tab.run(`meh.hear({ tell: "sending", messages: ${JSON.stringify(sent)} }); await new Promise(requestAnimationFrame)`);
const said = (seq: number, id: string, text: string, more: object = {}) => ({ seq, at_ms: NOW, kind: "user_message", id, device: DEVICE, content: [{ type: "text", text }], ...more });
const last = async (tab: Tab) => (await calls(tab)).filter(({ call }) => !["closable", "queues"].includes(call)).at(-1) as { call: string; message?: string; text?: string };
const press = (tab: Tab, title: string) => tab.run(`[...document.querySelectorAll('.tray [title="${title}"]')].find((button) => !button.hidden).click()`);
const seen = (tab: Tab, selector: string) => tab.run<string>(`await new Promise(requestAnimationFrame); const node = document.querySelector(${JSON.stringify(selector)}); return !node || node.hidden ? "" : node.innerText`);
const times = (text: string, words: string) => text.split(words).length - 1;

test("a message shows before the log has it, and only once when it does", async () => {
  const { tab, scene } = await host.open("finished");
  await send(tab, message("landed", "Now do the other one"));
  assert.match(await seen(tab, ".sending"), /Now do the other one/);
  const top = () => tab.run<number>("return [...document.querySelectorAll('.you .what')].at(-1).getBoundingClientRect().top");
  await tab.run(atRest);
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
  await tab.run(`meh.hear({ tell: "load", thread: "01JTHREAD0000000000000NEW1", summary: ${JSON.stringify({ ...scene.summary, seq: 0, pr: null })}, events: [], place: null, sending: ${JSON.stringify([first])}, picturesHere: [] })`);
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
  await send(tab, message("a", "Once only"), message("b", "Once only", { waits_for: "atlas", starts: true }));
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
  const waiting = message("a", "Now teh tests", { busy: false, waits_for: "atlas" });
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
  await tab.run(`meh.hear({ tell: "load", thread: "01JTHREAD0000000000000NEW1", summary: ${JSON.stringify({ ...scene.summary, seq: 0, pr: null })}, events: [], place: null, sending: ${JSON.stringify([first])}, picturesHere: [] })`);
  await press(tab, "Edit");
  assert.equal(await tab.run("return document.querySelectorAll('.tray textarea').length"), 0);
  const back = await last(tab);
  assert.deepEqual([back.call, back.message], ["takeBack", "a"]);
});

test("a thread that didn't start and was made elsewhere is changed where it is", async () => {
  const { tab, scene } = await host.open("finished");
  const first = message("a", "Fix the race", { busy: false, starts: true, not_sent: "Linux-01 is offline." });
  await tab.run(`meh.hear({ tell: "load", thread: "01JTHREAD0000000000000NEW1", summary: ${JSON.stringify({ ...scene.summary, seq: 0, pr: null })}, events: [], place: null, sending: ${JSON.stringify([first])}, picturesHere: [] })`);
  await press(tab, "Edit");
  assert.equal(await tab.run("return document.querySelectorAll('.tray textarea').length"), 1);
});

test("a message that lands in the queue while it's open stays open", async () => {
  const { tab, scene } = await host.open("running");
  await send(tab, message("a", "And one more thing", { busy: false, waits_for: "atlas" }));
  await press(tab, "Edit");
  const editing = "return document.querySelectorAll('.tray textarea').length";
  const seq = scene.events.length + 1;
  await tab.run(`meh.hear({ tell: "append", event: ${JSON.stringify(said(seq, "a", "And one more thing", { queued: true }))}, summary: ${JSON.stringify({ ...scene.summary, seq })} })`);
  await tab.run("await new Promise(requestAnimationFrame)");
  assert.equal(await tab.run(editing), 1);
  assert.equal(times(await seen(tab, ".tray"), "Waiting for atlas"), 0);
});

test("what an agent wrote stays out of the tray while it waits, and names it while sending", async () => {
  const { tab } = await host.open("finished");
  const from = { thread: "01JTHREAD0000000000000PAR1", title: "Parent" };
  const words = 'From the thread "Parent", not the person:\n\nUse the small model';
  await send(tab, message("a", words, { from, busy: false, waits_for: "atlas" }));
  assert.equal(await tab.run("return document.querySelector('.tray').hidden"), true);
  await send(tab, message("a", words, { from, busy: false, not_sent: "It couldn't be sent." }));
  assert.equal(await tab.run("return document.querySelector('.tray').hidden"), true);
  await send(tab, message("a", words, { from }));
  assert.match(await seen(tab, ".sending"), /From\s+Parent/);
  assert.deepEqual(tab.errors, []);
});

const absent = (tab: Tab, thread: string, now: object | null) => tab.run(`meh.hear({ tell: "absent", thread: ${JSON.stringify(thread)}, absent: ${JSON.stringify(now)} }); await new Promise(requestAnimationFrame)`);
const offline = { name: "maximus", why: "offline", since_ms: null };

test("above the queue it says why nothing goes out, and says it once", async () => {
  const { tab, scene } = await host.open("finished");
  await absent(tab, scene.thread, offline);
  assert.match(await seen(tab, ".tray"), /^maximus is offline\.\s+What you send goes out when it's back\.$/);
  assert.deepEqual((await calls(tab)).filter(({ call }) => call === "queues"), [], "there's no queue");
  await send(tab, message("a", "Go ahead", { busy: false, waits_for: "maximus" }));
  assert.match(await seen(tab, ".tray"), /^maximus is offline\.\s+This goes out when it's back\. You can close the app\.\s+Go ahead$/);
  assert.equal(await seen(tab, ".sending"), "", "it isn't in the conversation");
  await absent(tab, scene.thread, null);
  await send(tab);
  assert.equal(await tab.run("return document.querySelector('.tray').hidden"), true);
  assert.deepEqual(tab.errors, []);
});

test("a message only this device has says so while the gateway is away", async () => {
  const { tab, scene } = await host.open("finished");
  const away = { name: "atlas", why: "cant_reach_gateway", since_ms: null };
  await absent(tab, scene.thread, away);
  assert.equal(await seen(tab, ".tray"), "", "nothing waits for it");
  await send(tab, message("a", "Go ahead", { busy: false, waits_for: "atlas", is_only_here: true }));
  assert.match(await seen(tab, ".tray"), /^Can't reach atlas\.\s+Your message is only on this device until you're connected\./);
});

test("a message its device doesn't answer for moves to the queue, and back once it does", async () => {
  const { tab } = await host.open("finished");
  await send(tab, message("a", "Go ahead", { handed_to: "maximus" }));
  assert.match(await seen(tab, ".sending"), /Go ahead/);
  assert.equal(await seen(tab, ".tray"), "");
  await tab.run("passes(5000)");
  assert.match(await seen(tab, ".tray"), /^maximus isn't answering\.\s+Still trying\. Your message is saved\.\s+Go ahead$/);
  assert.equal(await seen(tab, ".sending"), "");
  await send(tab);
  assert.equal(await seen(tab, ".tray"), "");
  assert.deepEqual(tab.errors, []);
});

test("what's behind a message its device doesn't answer for moves along, in order", async () => {
  const { tab } = await host.open("finished");
  const content = [{ type: "image", mime: "image/svg+xml", data: { blob: "blob-screen-1", bytes: 1 } }];
  await send(tab, message("a", "Go ahead", { handed_to: "maximus" }), message("b", "", { content }), message("c", "Then stop"));
  await tab.run("passes(5000)");
  assert.match(await seen(tab, ".tray"), /isn't answering\.[^]*Go ahead[^]*1 image[^]*Then stop$/);
  assert.equal(await seen(tab, ".sending"), "");
  assert.deepEqual(tab.errors, []);
});

test("a message that waits for another device still says so", async () => {
  const { tab, scene } = await host.open("finished");
  await absent(tab, scene.thread, offline);
  await send(tab, message("a", "Go ahead", { busy: false, waits_for: "borealis" }));
  assert.match(await seen(tab, ".tray"), /^maximus is offline\.\s+What you send goes out when it's back\.\s+Go ahead\s+Waiting for borealis$/);
});

test("one with a picture may take longer than that", async () => {
  const { tab } = await host.open("finished");
  const content = [{ type: "image", mime: "image/svg+xml", data: { blob: "blob-screen-1", bytes: 1 } }];
  await send(tab, message("a", "", { handed_to: "maximus", content }));
  await tab.run("passes(5000)");
  assert.equal(await seen(tab, ".tray"), "");
});

test("on a phone the line stands alone until something waits", async () => {
  const { tab, scene } = await host.open("finished", { platform: "mobile", width: 360 });
  const summary = () => tab.run("return document.querySelector('.tray-line').checkVisibility()");
  await absent(tab, scene.thread, offline);
  assert.equal(await summary(), false);
  await send(tab, message("a", "Go ahead", { busy: false, waits_for: "maximus" }));
  assert.equal(await summary(), true);
  assert.match(await seen(tab, ".tray"), /^maximus is offline\.\s+This goes out when it's back\. You can close the app\.\s+1 queued/);
});
