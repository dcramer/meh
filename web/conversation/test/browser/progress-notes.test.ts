import assert from "node:assert/strict";
import { test } from "node:test";
import type { ConversationView, EventKind } from "../../src/proto.ts";
import { finished, log, said, started, step, you } from "../log-of.ts";
import type { Tab } from "./chrome.ts";
import { frame, hostForTests, teller } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

async function open(events: EventKind[], view: ConversationView) {
  const opened = await host.open("finished", { edit: (scene) => {
    scene.events = log(...events);
    scene.summary = { ...scene.summary, seq: scene.events.length, pr: null };
  } });
  await opened.tab.run(`meh.hear({ tell: "viewMode", view: "${view}" }); ${frame}`);
  return opened;
}

const picture = { type: "image", mime: "image/svg+xml", data: { base64: Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"/>').toString("base64") } } as const;
const work: EventKind[] = [
  you("ask", "Fix the export"), started,
  said("look", "I'll look at the export."), step("s1", "run", "npm test", { status: "failed" }), step("s2", "read", "src/export.ts", { result: [picture] }), step("s3", "search", "lockPage"),
  said("found", "The lock is dropped too early."), step("s4", "edit", "src/export.ts"),
];
const done: EventKind[] = [...work, said("fixed", "Fixed."), finished];

const seen = (tab: Tab) => tab.run<string[]>(`return [...document.querySelectorAll(".log :is(.you, .theirs, .agent, .fold, .step-line)")].filter((node) => node.checkVisibility()).map((node) => (node.querySelector(":scope > .said, :scope > .act, .md, .what") ?? node).textContent.replace(/\\s+/g, " ").trim())`);
const press = (tab: Tab, what: string) => tab.run(`document.querySelector(${JSON.stringify(what)}).click(); ${atRest}`);

test("Transcript still shows every note once the turn ends", async () => {
  const { tab, scene } = await open(work, "transcript");
  const tell = teller(tab, scene);
  await tell(said("fixed", "Fixed."));
  await tell(finished);
  const notes = (await seen(tab)).filter((line) => !line.startsWith("Worked for"));
  assert.deepEqual(notes, ["Fix the export", "I'll look at the export.", "The lock is dropped too early.", "Fixed."]);
  assert.deepEqual(tab.errors, []);
});

test("Summary folds the notes, and finding a step shows them with each run of steps in one line", async () => {
  const { tab } = await open(done, "summary");
  assert.deepEqual(await seen(tab), ["Fix the export", "Worked for 8m 00s", "Fixed."]);
  await tab.run(`meh.hear({ tell: "find", seq: 6, words: ["lockPage"] }); ${atRest}`);
  const steps = ["Ran npm testIt failed.", "Read export.ts", "Searched for lockPage"];
  assert.deepEqual(await seen(tab), ["Fix the export", "Worked for 8m 00s", "I'll look at the export.", "3 steps, 1 failed", ...steps, "The lock is dropped too early.", "Edited export.ts", "Fixed."]);
  await press(tab, ".group > .step-line");
  assert.deepEqual((await seen(tab)).slice(2, 5), ["I'll look at the export.", "3 steps, 1 failed", "The lock is dropped too early."]);
  assert.equal(await tab.run("return document.querySelectorAll('.group > .gallery').length"), 1, "a closed line still shows its pictures");
  await press(tab, ".fold > .act");
  assert.deepEqual(await seen(tab), ["Fix the export", "Worked for 8m 00s", "Fixed."]);
  assert.deepEqual(tab.errors, []);
});

test("Summary keeps the notes in sight while the turn runs, and folds them once it ends", async () => {
  const { tab, scene } = await open(work, "summary");
  const notes = ["I'll look at the export.", "The lock is dropped too early."];
  const prose = async () => (await seen(tab)).filter((line) => !/^Work(ing|ed) for/.test(line));
  assert.deepEqual(await prose(), ["Fix the export", ...notes]);
  const tell = teller(tab, scene);
  await tell(said("fixed", "Fixed."));
  assert.deepEqual(await prose(), ["Fix the export", ...notes, "Fixed."]);
  await tell(finished);
  assert.deepEqual(await prose(), ["Fix the export", "Fixed."]);
  assert.deepEqual(tab.errors, []);
});
