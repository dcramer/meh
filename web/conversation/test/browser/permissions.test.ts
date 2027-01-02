import assert from "node:assert/strict";
import { test } from "node:test";
import type { PermissionRow } from "../../src/proto.ts";
import { calls, frame, hostForTests } from "./host.ts";

const host = hostForTests();

const LOOK = `[...document.querySelectorAll(".permission, .entry.line")].map((node) => ({
  words: node.innerText.replace(/\\s+/g, " ").trim(),
  buttons: [...node.querySelectorAll("button")].filter((button) => !button.hidden).map((button) => button.textContent),
}))`;

test("Review and Not now only tell the app which request", async () => {
  const { tab, scene } = await host.open("permission");
  const [row] = scene.permissions!;
  const press = (name: string) => tab.run(`[...document.querySelectorAll(".permission button")].find((one) => one.textContent === "${name}").click()`);
  await press("Review");
  await press("Not now");
  const said = (await calls(tab)).flatMap((it) => (it.call === "reviewPermission" || it.call === "declinePermission" ? [[it.call, it.permission]] : /answer/i.test(it.call) ? [[it.call]] : []));
  assert.deepEqual(said, [["reviewPermission", row!.id], ["declinePermission", row!.id]]);
  assert.deepEqual(tab.errors, []);
});

test("each state of a request says only what the gateway said", async () => {
  for (const [name, words, buttons] of [
    ["permission", "Claude needs your permission Add Postgres from acme/tools?", ["Not now", "Review"]],
    ["permissionAgain", "Claude needs your permission Add Postgres from acme/tools? GitHub didn't answer, so nothing was added.", ["Not now", "Review"]],
    ["permissionElsewhere", "Claude needs your permission Add Postgres from acme/tools? Review it in the desktop app.", ["Not now"]],
    ["permissionApproved", "You allowed this Adding Postgres", []],
    ["permissionLater", "Finishing Adding Postgres", []],
    ["permissionDone", "You added Postgres from acme/tools", []],
    ["permissionDeclined", "You didn't add Postgres", []],
    ["permissionForgotten", "Claude needs your permission to add Postgres from acme/tools.", []],
    ["permissionOver", "You added Postgres from acme/tools", []],
  ] as const) {
    const { tab } = await host.open(name);
    const shown = await tab.run<{ words: string; buttons: string[] }[]>(`return ${LOOK}`);
    const its = shown.filter((one) => one.words.includes("Postgres"));
    assert.equal(its.length, 1, `${name}: ${JSON.stringify(shown)}`);
    assert.ok(its[0]!.words.startsWith(words), `${name}: ${its[0]!.words}`);
    assert.deepEqual(its[0]!.buttons, buttons, name);
  }
});

test("a request keeps the keyboard as it changes, and is said once", async () => {
  const { tab, scene } = await host.open("permission");
  const tell = (rows: PermissionRow[]) => tab.run(`meh.hear({ tell: "permissions", thread: ${JSON.stringify(scene.thread)}, rows: ${JSON.stringify(rows)} }); ${frame}`);
  const aloud = () => tab.run<string>("return document.querySelector('.aloud[role=status]').textContent");
  assert.equal(await aloud(), "", "what was there isn't news");
  await tab.run("document.querySelector('.permission .main').focus()");
  await tell([{ ...scene.permissions![0]!, trouble: "GitHub didn't answer." }]);
  assert.equal(await tab.run("return document.activeElement.textContent"), "Review");
  assert.equal(await aloud(), "Claude needs your permission. Add Postgres from acme/tools? GitHub didn't answer.");
  await tell([]);
  assert.equal(await tab.run("return !!document.querySelector('.permission')"), false);
  await tell(scene.permissions!);
  assert.deepEqual(await tab.run("return [...document.querySelectorAll('.permission button')].filter((button) => !button.hidden).map((button) => button.textContent)"), ["Not now", "Review"]);
});

test("a declined request is said once it says so, and not in another thread", async () => {
  const { tab, scene } = await host.open("permission");
  const [row] = scene.permissions!;
  const tell = (now: Partial<PermissionRow>) =>
    tab.run(`meh.hear({ tell: "permissions", thread: ${JSON.stringify(scene.thread)}, rows: ${JSON.stringify([{ ...row!, stage: "declined", says: "", can_review: false, can_decline: false, ...now }])} }); ${frame}`);
  const aloud = () => tab.run<string>("return document.querySelector('.aloud[role=status]').textContent");
  await tell({});
  assert.equal(await aloud(), "", "its title alone would sound like it's asked again");
  await tell({ title: "You didn't add Postgres" });
  assert.equal(await aloud(), "You didn't add Postgres.");
  const other = { tell: "load", thread: "another", summary: scene.summary, events: scene.events, place: null, sending: [], picturesHere: [] };
  await tab.run(`meh.hear(${JSON.stringify(other)}); ${frame}`);
  assert.equal(await aloud(), "");
});

test("a request shows beside a tab, too", async () => {
  const { tab, scene } = await host.open("permission", { width: 900, height: 600 });
  await tab.run(`meh.hear({ tell: "strip", on: true }); ${frame}`);
  const height = () => tab.run<number>("return posted.filter((one) => one.call === 'strip').at(-1).height");
  assert.equal(await tab.run("return document.querySelectorAll('.strip .permission').length"), 1);
  assert.ok((await height()) > 40);
  await tab.run(`meh.hear({ tell: "permissions", thread: ${JSON.stringify(scene.thread)}, rows: [] }); ${frame}`);
  assert.equal(await tab.run("return document.querySelectorAll('.strip .permission').length"), 0);
  assert.equal(await height(), 0);
});

test("a request can be answered while its conversation is out of reach", async () => {
  const { tab, scene } = await host.open("permissionOutOfReach");
  await tab.run(`meh.hear({ tell: "absent", thread: ${JSON.stringify(scene.thread)}, absent: { name: "linux-02", why: "offline", since_ms: null } }); ${frame}`);
  const lines = () => tab.run<string[]>("return [...document.querySelectorAll('main .entry')].filter((node) => node.checkVisibility()).map((node) => node.innerText.replace(/\\s+/g, ' ').trim())");
  const [why, asks, ...more] = await lines();
  assert.match(why!, /^linux-02 is offline\. This conversation will be available when it reconnects\./);
  assert.match(asks!, /Add Postgres from acme\/tools\? Not now Review$/);
  assert.deepEqual(more, []);
});

test("an awaited sign-in card sends connectAwaited and cancelAwaited, and shows in strip", async () => {
  const { tab, scene } = await host.open("awaitedSignIn", { width: 900, height: 600 });
  const [row] = scene.awaitedSignIns!;
  await tab.run(`document.querySelector(".permission button.main").click()`);
  const first = (await calls(tab)).filter((it) => it.call === "connectAwaited");
  assert.deepEqual(first.map((it) => it.owner), [row!.id]);

  await tab.run(`meh.hear({ tell: "awaitedSignIns", thread: ${JSON.stringify(scene.thread)}, rows: ${JSON.stringify([{ ...row!, inProgress: "Finish in your browser" }])} }); ${frame}`);
  assert.equal(await tab.run("return document.querySelector('.permission [role=status]').textContent"), "Finish in your browser");
  await tab.run(`document.querySelector(".permission button:not([hidden])").click()`);
  const canceled = (await calls(tab)).filter((it) => it.call === "cancelAwaited");
  assert.deepEqual(canceled.map((it) => it.owner), [row!.id]);

  await tab.run(`meh.hear({ tell: "strip", on: true }); ${frame}`);
  assert.equal(await tab.run("return document.querySelectorAll('.strip .permission').length"), 1);
  await tab.run(`meh.hear({ tell: "awaitedSignIns", thread: ${JSON.stringify(scene.thread)}, rows: [] }); ${frame}`);
  assert.equal(await tab.run("return document.querySelectorAll('.strip .permission').length"), 0);
  assert.deepEqual(tab.errors, []);
});
