import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { type Tab } from "./chrome.ts";
import { start } from "./host.ts";

let host: Awaited<ReturnType<typeof start>>;
before(async () => void (host = await start()));
after(() => host.close());

const DEVICE = "01JDEVICE00000000000000002";
const message = (number: number, text: string, more: object = {}) => ({ number, at_ms: Date.now(), queued: false, content: [{ type: "text", text }], ...more });
const send = (tab: Tab, sent: object) => tab.run(`meh.sending(${JSON.stringify(sent)})`);
const seen = (tab: Tab, selector: string) => tab.run<string>(`await new Promise(requestAnimationFrame); const node = document.querySelector(${JSON.stringify(selector)}); return !node || node.hidden ? "" : node.innerText`);
const times = (text: string, words: string) => text.split(words).length - 1;

test("a message shows before the log has it, and only once when it does", async () => {
  const { tab, scene } = await host.open("finished");
  await send(tab, message(1, "Now do the other one"));
  assert.match(await seen(tab, ".sending"), /Now do the other one/);
  const top = () => tab.run<number>("return [...document.querySelectorAll('.you .what')].at(-1).getBoundingClientRect().top");
  await tab.until("return parseInt(document.querySelector('.stage').style.height) < 200 && !document.getAnimations().some((a) => a.playState === 'running')");
  const was = await top();
  const seq = scene.events.length + 1;
  const event = { seq, at_ms: Date.now(), kind: "user_message", id: "landed", device: DEVICE, content: [{ type: "text", text: "Now do the other one" }] };
  await tab.run(`meh.append(${JSON.stringify(event)}, ${JSON.stringify({ ...scene.summary, seq })}, 1)`);
  assert.equal(await seen(tab, ".sending"), "");
  assert.equal(times(await seen(tab, "main"), "Now do the other one"), 1);
  assert.equal(await tab.run("return document.querySelector('.log > .turn:last-child').classList.contains('arrives')"), false);
  assert.ok(Math.abs((await top()) - was) < 2);
  assert.deepEqual(tab.errors, []);
});

test("a new thread shows its first message before it has a log", async () => {
  const { tab, scene } = await host.open("finished");
  const late = message(1, "Hello there", { at_ms: Date.now() - 5000 });
  await tab.run(`meh.load("01JTHREAD0000000000000NEW1", ${JSON.stringify({ ...scene.summary, seq: 0, pr: null })}, [], null, ${JSON.stringify([late])})`);
  assert.match(await seen(tab, "main"), /Hello there\s+Getting its worktree ready\.$/);
});

test("it says it's sending only when that takes a while", async () => {
  const { tab } = await host.open("finished");
  await send(tab, message(1, "Slowly"));
  assert.doesNotMatch(await seen(tab, ".sending"), /Sending\./);
  await tab.until("return document.querySelector('.sending').innerText.includes('Sending.')");
});

test("a message that couldn't be sent goes away", async () => {
  const { tab } = await host.open("finished");
  await send(tab, message(1, "First"));
  await send(tab, message(2, "Second"));
  await tab.run("meh.unsent(1)");
  const left = await seen(tab, ".sending");
  assert.match(left, /Second/);
  assert.doesNotMatch(left, /First/);
});

test("while the agent works, a message on its way waits in the tray and can't be changed yet", async () => {
  const { tab } = await host.open("running");
  await send(tab, message(1, "And one more thing", { queued: true }));
  assert.match(await seen(tab, ".tray"), /And one more thing/);
  assert.equal(await seen(tab, ".sending"), "");
  assert.equal(await tab.run("return [...document.querySelectorAll('.tray li:last-child .tray-actions .link')].filter((b) => b.textContent !== 'Stop and send').every((b) => b.disabled)"), true);
  await tab.run("meh.unsent(1)");
  assert.doesNotMatch(await seen(tab, ".tray"), /And one more thing/);
});
