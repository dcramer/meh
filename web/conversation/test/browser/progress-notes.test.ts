import assert from "node:assert/strict";
import { test } from "node:test";
import type { EventKind } from "../../src/proto.ts";
import { finished, log, said, started, step, you } from "../log-of.ts";
import type { Tab } from "./chrome.ts";
import { frame, hostForTests, teller } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

const open = (events: EventKind[], options: { height?: number } = {}) =>
  host.open("finished", { ...options, edit: (scene) => {
    scene.events = log(...events);
    scene.summary = { ...scene.summary, seq: scene.events.length, pr: null };
  } });

const picture = { type: "image", mime: "image/svg+xml", data: { base64: Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"/>').toString("base64") } } as const;
const work: EventKind[] = [
  you("ask", "Fix the export"), started,
  said("look", "I'll look at the export."), step("s1", "run", "npm test", { status: "failed" }), step("s2", "read", "src/export.ts", { result: [picture] }), step("s3", "search", "lockPage"),
  said("found", "The lock is dropped too early."), step("s4", "edit", "src/export.ts"),
];
const done: EventKind[] = [...work, said("fixed", "Fixed."), finished];

const seen = (tab: Tab) => tab.run<string[]>(`return [...document.querySelectorAll(".log :is(.you, .theirs, .agent, .fold, .step-line)")].filter((node) => node.checkVisibility()).map((node) => (node.querySelector(":scope > .said, :scope > .act, .md, .what") ?? node).textContent.replace(/\\s+/g, " ").trim())`);
const press = (tab: Tab, what: string) => tab.run(`document.querySelector(${JSON.stringify(what)}).click(); ${atRest}`);

test("a finished turn is one row and its answer, and the row opens to the notes with their steps in one line each", async () => {
  const { tab } = await open(done);
  assert.deepEqual(await seen(tab), ["Fix the export", "Worked for 7m 00s", "Fixed."]);
  await press(tab, ".fold > .act");
  assert.deepEqual(await seen(tab), ["Fix the export", "Worked for 7m 00s", "I'll look at the export.", "3 steps, 1 failed", "The lock is dropped too early.", "Edited export.ts", "Fixed."]);
  assert.equal(await tab.run("return document.querySelectorAll('.group > .gallery').length"), 1, "a closed line still shows its pictures");
  await press(tab, ".group > .step-line");
  assert.deepEqual((await seen(tab)).slice(3, 7), ["3 steps, 1 failed", "Ran npm testIt failed.", "Read export.ts", "Searched for lockPage"]);
  assert.equal(await tab.run("return document.querySelectorAll('.did .gallery').length"), 1);
  await press(tab, ".fold > .act");
  await press(tab, ".fold > .act");
  assert.equal((await seen(tab)).length, 7, "it starts closed again");
  assert.deepEqual(tab.errors, []);
});

test("finding a step opens the line it's in", async () => {
  const { tab } = await open(done);
  await tab.run(`meh.hear({ tell: "find", seq: 6, words: ["lockPage"] }); ${atRest}`);
  assert.ok((await seen(tab)).includes("Searched for lockPage"));
  assert.deepEqual(tab.errors, []);
});

test("work you opened while it ran stays open when the turn ends", async () => {
  const { tab, scene } = await open(work);
  const tell = teller(tab, scene);
  await tab.run(`[...document.querySelectorAll(".fold > .act")].at(-1).click(); ${frame}`);
  assert.ok((await seen(tab)).includes("Edited export.ts"));
  await tell(said("fixed", "Fixed."));
  await tell(finished);
  assert.deepEqual((await seen(tab)).slice(2), ["I'll look at the export.", "3 steps, 1 failed", "The lock is dropped too early.", "Edited export.ts", "Fixed."]);
  assert.deepEqual(tab.errors, []);
});

test("notes you're reading when the turn ends don't fold away under you", async () => {
  const notes = Array.from({ length: 30 }, (_, i) => [said(`n${i}`, `Note ${i} about the export and its lock.`), step(`w${i}`, "read", `src/${i}.ts`)]).flat();
  const { tab, scene } = await open([you("ask", "Fix the export"), started, ...notes], { height: 400 });
  const tell = teller(tab, scene);
  await tab.run(`document.querySelector('[data-key="n10"]').scrollIntoView(); ${frame}`);
  const inView = () => tab.run<[string, number][]>(`return [...document.querySelectorAll(".agent")].map((node) => [node.dataset.key, Math.round(node.getBoundingClientRect().top)]).filter(([, top]) => top >= 0 && top < 400)`);
  const before = await inView();
  assert.ok(before.length > 3);
  await tell(said("fixed", "Fixed."));
  await tell(finished);
  await tab.run(atRest);
  const after = await inView();
  assert.deepEqual(after[0], before[0], "the first one stays where it is");
  assert.deepEqual(after.slice(0, before.length).map(([key]) => key), before.map(([key]) => key));
  await press(tab, ".fold > .act");
  assert.equal(await tab.run("return document.querySelector('.fold > .act').ariaExpanded"), "false", "the row still closes");
  assert.equal((await seen(tab)).length, 3);
  assert.deepEqual(tab.errors, []);
});

test("a place you left on a note comes back at the row it folded into", async () => {
  const turns = Array.from({ length: 20 }, (_, i): EventKind[] => [you(`ask${i}`), started, said(`note${i}`, "I'll look."), step(`read${i}`, "read", "a.ts"), said(`done${i}`, "Fixed. ".repeat(40)), finished]).flat();
  const { tab, scene } = await open(turns, { height: 400 });
  await tab.run(`meh.hear({ tell: "load", thread: ${JSON.stringify(scene.thread)}, summary: ${JSON.stringify(scene.summary)}, events: ${JSON.stringify(scene.events)}, place: { key: "note9", offset: 60 }, sending: [], picturesHere: [] }); ${atRest}`);
  const top = await tab.run<number>(`return document.querySelector('[data-key="ask9"]').closest(".turn").querySelector(".fold").getBoundingClientRect().top - document.querySelector(".scroll").getBoundingClientRect().top`);
  assert.ok(Math.abs(top - 60) < 2, `the row is at ${top}`);
  assert.deepEqual(tab.errors, []);
});
