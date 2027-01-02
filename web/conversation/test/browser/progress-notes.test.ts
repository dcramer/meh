import assert from "node:assert/strict";
import { test } from "node:test";
import type { ConversationView, EventKind } from "../../src/proto.ts";
import { delivered, finished, log, queued, said, started, step, you } from "../log-of.ts";
import { ISLANDS, WOKEN_LAST_WORDS, islandsThread } from "../mid-turn-exchanges.ts";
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

test("Summary folds the notes of a long turn you wrote in, and opening its row shows them", async () => {
  const { tab } = await host.open("finished", { edit: (scene) => {
    scene.events = islandsThread();
    scene.summary = { ...scene.summary, seq: scene.events.length, pr: null };
  } });
  await tab.run(`meh.hear({ tell: "viewMode", view: "summary" }); ${frame}`);
  const drawn = (text: string) => text.replaceAll("`", "");
  const saidAfter = Object.entries(ISLANDS.said);
  const stays = saidAfter.filter(([seq]) => !(ISLANDS.folds as number[]).includes(Number(seq))).map(([, text]) => drawn(text));
  const lines = await seen(tab);
  const from = lines.indexOf(stays[0]!);
  assert.match(lines[from - 1]!, /^Worked for /);
  assert.deepEqual(lines.slice(from), [...stays, "Worked for 18s", WOKEN_LAST_WORDS]);
  await tab.run(`[...document.querySelectorAll(".fold > .act")].at(-2).click(); ${atRest}`);
  const opened = await seen(tab);
  for (const [, text] of saidAfter) assert.ok(opened.includes(drawn(text)), text);
  assert.deepEqual(tab.errors, []);
});

const note = (tab: Tab) => tab.run<string>(`return document.querySelector(".latest-note")?.textContent ?? ""`);
const noteHeight = (tab: Tab) => tab.run<number>(`return document.querySelector(".latest-note").offsetHeight`);

test("Summary shows only the latest note while the turn runs, and the answer once it ends", async () => {
  const { tab, scene } = await open(work.slice(0, 3), "summary");
  const tell = teller(tab, scene);
  const prose = async () => (await seen(tab)).filter((line) => !/^Work(ing|ed) for/.test(line));
  assert.deepEqual([await prose(), await note(tab)], [["Fix the export"], "I'll look at the export."]);
  const height = await noteHeight(tab);
  await tell(step("s1", "run", "npm test"));
  await tell(said("found", "The **lock** is dropped too early, so the second worker starts over and both of them write the same page into the file."));
  assert.deepEqual([await prose(), (await note(tab)).slice(0, 29)], [["Fix the export"], "The lock is dropped too early"]);
  assert.equal(await noteHeight(tab), height, "a longer note moves nothing");
  await tab.run(`meh.hear({ tell: "live", live: { live: "thinking", summary: "Comparing both workers" } }); ${frame}`);
  assert.equal(await tab.run("return document.querySelector('.fold-status').textContent"), "Thinking");
  assert.equal(await tab.run("return document.querySelectorAll('.now-thought').length"), 0, "a thought doesn't push the note away");
  await tell(said("fixed", "Fixed."));
  assert.deepEqual([await prose(), await note(tab)], [["Fix the export"], "Fixed."]);
  await tell(finished);
  assert.deepEqual([await prose(), await note(tab)], [["Fix the export", "Fixed."], ""]);
  assert.deepEqual(tab.errors, []);
});

test("an opened row shows the notes and what runs now, and keeps them as more come", async () => {
  const { tab, scene } = await open(work, "summary");
  const tell = teller(tab, scene);
  await tab.run(`document.querySelector(".fold > .act").click(); ${frame} ${frame}`);
  const lines = async () => (await seen(tab)).filter((line) => !/^Work(ing|ed) for/.test(line));
  const before = ["Fix the export", "I'll look at the export.", "3 steps, 1 failed", "The lock is dropped too early.", "Edited export.ts"];
  assert.deepEqual([await lines(), await note(tab)], [before, ""]);
  await tell(step("s5", "run", "npm run build", { status: "running" }));
  assert.match((await lines()).at(-1)!, /npm run build/);
  await tell(step("s5", "run", "npm run build"));
  await tell(said("fixed", "Fixed."));
  await tell(finished);
  assert.deepEqual((await lines()).filter((line) => !/export\.ts|build/.test(line)), ["Fix the export", "I'll look at the export.", "3 steps, 1 failed", "The lock is dropped too early.", "Fixed."]);
  assert.deepEqual(tab.errors, []);
});

test("writing while it works brings the note you answer into the conversation", async () => {
  const { tab, scene } = await open(work, "summary");
  const tell = teller(tab, scene);
  await tell(queued("u", "Is it the lock?"));
  await tell(delivered("u"));
  await tell(said("yes", "Yes."));
  const prose = (await seen(tab)).filter((line) => !/^Work(ing|ed) for/.test(line));
  assert.deepEqual([prose, await note(tab)], [["Fix the export", "The lock is dropped too early.", "Is it the lock?", "Yes."], ""]);
  assert.deepEqual(tab.errors, []);
});

const order = (tab: Tab) => tab.run<string[]>(`return [...document.querySelectorAll(".turn:last-child > *")].filter((node) => node.checkVisibility()).map((node) => ["fold", "latest-note", "now-line", "agent", "you"].find((name) => node.classList.contains(name)) ?? "other")`);

test("the latest note is under its row, unless it's newer than every message in sight", async () => {
  const { tab, scene } = await open([you("ask", "Fix the export"), started, said("a", "I'll look."), step("s1", "run", "npm test")], "summary");
  const tell = teller(tab, scene);
  assert.deepEqual(await order(tab), ["you", "fold", "latest-note"]);
  await tell(said("b", "Two causes:\n\n- the lock\n- the cache"));
  assert.deepEqual([await order(tab), await note(tab)], [["you", "fold", "latest-note", "agent", "now-line"], "I'll look."]);
  await tell(said("c", "Fixing the lock first."));
  assert.deepEqual([await order(tab), await note(tab)], [["you", "fold", "agent", "now-line", "latest-note"], "Fixing the lock first."]);
  assert.deepEqual(tab.errors, []);
});

test("a turn that waits for a limit keeps its latest note in sight", async () => {
  const { tab, scene } = await open(work, "summary");
  await teller(tab, scene)({ kind: "paused", window: "5-hour", until_ms: 2_000_000_000_000, auto_resume: true, tries_again: false });
  assert.equal(await note(tab), "The lock is dropped too early.");
  assert.deepEqual(tab.errors, []);
});

test("the first note takes the place of the thought before it, and moves nothing", async () => {
  const { tab, scene } = await open(work.slice(0, 2), "summary");
  await tab.run(`meh.hear({ tell: "live", live: { live: "thinking", summary: ${JSON.stringify("The worker may drop its lock too early. ".repeat(12))} } }); ${frame}`);
  const height = () => tab.run<number>(`return document.querySelector(".turn:last-child").offsetHeight`);
  const before = await height();
  await teller(tab, scene)(said("look", "I'll look at the export."));
  assert.deepEqual([await order(tab), await height()], [["you", "fold", "latest-note"], before]);
  assert.deepEqual(tab.errors, []);
});

test("a permission request shows below the latest note, which stays there", async () => {
  const { tab, scene } = await open(work.slice(0, 3), "summary");
  const tell = teller(tab, scene);
  await tell({ kind: "note", text: "Claude needs your permission to add Postgres.", permission: { id: "p" } });
  assert.deepEqual([(await order(tab)).slice(0, 4), await note(tab)], [["you", "fold", "latest-note", "other"], "I'll look at the export."]);
  assert.deepEqual(tab.errors, []);
});
