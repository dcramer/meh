import assert from "node:assert/strict";
import { test } from "node:test";
import { many } from "../../dev/script.ts";
import type { Event, EventKind, Matches } from "../../src/proto.ts";
import type { Tab } from "./chrome.ts";
import { NOW, calls, hostForTests, teller } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();
const usage = { input: 0, output: 0, cache_read: 0, cache_write: 0 };
const text = (words: string) => [{ type: "text" as const, text: words }];
const filler = "A line that says nothing much.\n\n".repeat(40);
const lines = Array.from({ length: 60 }, (_, i) => (i === 3 ? "the needle is here" : `line ${i}`)).join("\n");
const told: EventKind[] = [
  { kind: "user_message", id: "asked", device: "laptop", content: text(`${filler}Where is the **needle**?\n\n${filler}`) },
  { kind: "turn_started" },
  { kind: "step", id: "ran", action: "run", subject: "cat hay", status: "done", result: text(lines) },
  { kind: "step", id: "edited", action: "edit", subject: "hay.ts", status: "done", files: [{ path: "hay.ts", added: 1, removed: 1 }], result: text("@@ -1,1 +1,1 @@\n-const hay = 1;\n+const needle = 1;\n") },
  { kind: "agent_message", id: "answer", content: text(`${filler}One NEEDLE, and a second needle.\n\n${filler}`) },
  { kind: "turn_finished", outcome: "finished", usage },
];
const SEQ_BEFORE = many(3, 0).events.length;
const at = (i: number) => SEQ_BEFORE + i;
const MATCHES: Matches[] = [
  { seq: at(1), count: 1 },
  { seq: at(3), count: 1 },
  { seq: at(4), count: 1 },
  { seq: at(5), count: 2 },
];

const open = (options: Parameters<typeof host.open>[1] = {}) => host.open("long", {
  ...options,
  edit: (scene) => {
    const { events, summary } = many(3, NOW);
    const more: Event[] = told.map((kind, i) => ({ seq: at(i + 1), at_ms: NOW + i, ...kind }));
    const all = [...events, ...more];
    Object.assign(scene, { events: all, summary: { ...summary, seq: all.length } });
  },
});

const answers = (tab: Tab, matches: Matches[], more: object = {}) => tab.run(`
  const { words, after } = posted.findLast((said) => said.call === "needMatches");
  meh.hear({ tell: "matches", words, after, matches: ${JSON.stringify(matches)}, through: ${at(told.length)}, isCut: false, note: null, ...${JSON.stringify(more)} });
  ${atRest}`);
const type = (tab: Tab, words: string) => tab.run(`const field = document.querySelector(".find-field"); field.value = ${JSON.stringify(words)}; field.dispatchEvent(new Event("input")); ${atRest}`);
const press = (tab: Tab, key: string, more: object = {}) => tab.run(`document.querySelector(".find-field").dispatchEvent(new KeyboardEvent("keydown", { key: ${JSON.stringify(key)}, bubbles: true, cancelable: true, ...${JSON.stringify(more)} })); ${atRest}`);
const sees = (tab: Tab) => tab.run<{ says: string; here: string; around: string; isSeen: boolean; all: number }>(`
  const [range] = [...(CSS.highlights.get("current-match") ?? [])];
  const box = document.querySelector(".scroll").getBoundingClientRect();
  const bar = document.querySelector(".find").getBoundingClientRect();
  const rect = range?.getBoundingClientRect();
  return { says: document.querySelector(".find-count").textContent, here: String(range ?? ""), around: range?.startContainer.parentElement.closest("p, pre, .line, td, div").textContent.slice(0, 60) ?? "",
    isSeen: !!rect && rect.height > 0 && rect.top >= bar.bottom && rect.bottom <= box.bottom, all: (CSS.highlights.get("match")?.size ?? 0) };`);
const begin = async (tab: Tab) => {
  await tab.run(`meh.hear({ tell: "openFind" }); ${atRest}`);
  await type(tab, "needle");
};

test("it starts at what you read and goes through old messages, output and diffs", async () => {
  const { tab } = await open();
  await begin(tab);
  await answers(tab, MATCHES);
  const seen = [await sees(tab)];
  for (let i = 0; i < 5; i++) {
    await press(tab, "Enter");
    seen.push(await sees(tab));
  }
  assert.deepEqual(seen.map(({ says }) => says), ["5 of 5", "4 of 5", "3 of 5", "2 of 5", "1 of 5", "5 of 5"]);
  assert.deepEqual(seen.map(({ here }) => here), ["needle", "NEEDLE", "needle", "needle", "needle", "needle"]);
  assert.ok(seen.every(({ isSeen }) => isSeen), JSON.stringify(seen));
  await press(tab, "Enter", { shiftKey: true });
  assert.equal((await sees(tab)).says, "1 of 5");
  assert.deepEqual(tab.errors, []);
});

test("a match in the first line of a short thread isn't under the bar", async () => {
  const { tab } = await host.open("long", {
    edit: (scene) => {
      const events: Event[] = [told[0]!].map((kind, i) => ({ seq: i + 1, at_ms: NOW, ...kind, content: text("The needle") }) as Event);
      Object.assign(scene, { events, summary: { ...scene.summary, seq: 1 } });
    },
  });
  await begin(tab);
  await answers(tab, [{ seq: 1, count: 1 }], { through: 1 });
  assert.equal((await sees(tab)).isSeen, true);
  assert.deepEqual(tab.errors, []);
});

test("it goes through folded work in Summary too", async () => {
  const { tab } = await open();
  await tab.run(`meh.hear({ tell: "viewMode", view: "summary" }); ${atRest}`);
  await tab.until(`return document.documentElement.dataset.view === "summary"`);
  await begin(tab);
  await answers(tab, MATCHES);
  const seen = [await sees(tab)];
  for (let i = 0; i < 4; i++) {
    await press(tab, "Enter");
    seen.push(await sees(tab));
  }
  assert.deepEqual(seen.map(({ says }) => says), ["5 of 5", "4 of 5", "3 of 5", "2 of 5", "1 of 5"]);
  assert.ok(seen.every(({ isSeen }) => isSeen), JSON.stringify(seen));
  assert.deepEqual(tab.errors, []);
});

test("a space typed right after a word doesn't stop the search", async () => {
  const { tab } = await open();
  await tab.run(`meh.hear({ tell: "openFind" }); ${atRest}`);
  await tab.run(`const field = document.querySelector(".find-field");
    for (const words of ["needle", "needle "]) { field.value = words; field.dispatchEvent(new Event("input")); }`);
  await tab.until(`return posted.some((said) => said.call === "needMatches" && said.words === "needle")`);
});

test("a match in a diagram shows its code", async () => {
  const { tab, scene } = await host.open("finished", { edit: (s) => { s.events = []; s.summary.seq = 0; } });
  await teller(tab, scene)({ kind: "agent_message", id: "drawn", content: text("```mermaid\ngraph TD\n  A --> Needle\n```") });
  await tab.until("return document.querySelector('.is-mermaid .mermaid-img')?.naturalWidth > 0");
  await begin(tab);
  await answers(tab, [{ seq: 1, count: 1 }], { through: 1 });
  const { says, here, isSeen } = await sees(tab);
  assert.deepEqual({ says, here, isSeen }, { says: "1 of 1", here: "Needle", isSeen: true });
  assert.deepEqual(tab.errors, []);
});

test("a match in folded code unfolds it", async () => {
  const { tab, scene } = await host.open("finished", { edit: (s) => { s.events = []; s.summary.seq = 0; } });
  const lines = Array.from({ length: 120 }, (_, i) => (i === 90 ? "needle" : `line ${i}`)).join("\n");
  await teller(tab, scene)({ kind: "agent_message", id: "code", content: text("```text\n" + lines + "\n```") });
  assert.equal(await tab.run(`return !!document.querySelector(".code-scroll.is-folded")`), true);
  await begin(tab);
  await answers(tab, [{ seq: 1, count: 1 }], { through: 1 });
  const { says, here, isSeen } = await sees(tab);
  assert.deepEqual({ says, here, isSeen }, { says: "1 of 1", here: "needle", isSeen: true });
  assert.equal(await tab.run(`return !!document.querySelector(".code-scroll.is-folded")`), false);
  assert.deepEqual(tab.errors, []);
});

const opens = (kinds: EventKind[], more: object = {}) => host.open("long", {
  edit: (scene) => {
    const events = kinds.map((kind, i) => ({ seq: i + 1, at_ms: NOW + i, ...kind }) as Event);
    Object.assign(scene, { events, summary: { ...scene.summary, seq: events.length }, ...more });
  },
});
const finds = async (tab: Tab, words: string, matches: Matches[], through: number) => {
  await tab.run(`meh.hear({ tell: "openFind" }); ${atRest}`);
  await type(tab, words);
  await answers(tab, matches, { through });
};

const turnsAfter = (first: EventKind[], turns = 30): EventKind[] => [
  ...first,
  ...Array.from({ length: turns }, (_, i): EventKind[] => [
    { kind: "user_message", id: `q${i}`, device: "laptop", content: text("And then?") },
    { kind: "turn_started" },
    { kind: "agent_message", id: `a${i}`, content: text(filler) },
    { kind: "turn_finished", outcome: "finished", usage },
  ]).flat(),
];
const cutOutput: EventKind[] = [
  { kind: "user_message", id: "asked", device: "laptop", content: text("Look") },
  { kind: "turn_started" },
  { kind: "step", id: "ran", action: "run", subject: "cat hay", status: "done", brief: {} } as EventKind,
  { kind: "turn_finished", outcome: "finished", usage },
];
const holdsSteps = "const heard = window.heard; window.heard = (said) => said.call === 'needStep' ? void posted.push(said) : heard(said);";
const wholeStep = JSON.stringify({ id: "ran", action: "run", subject: "cat hay", status: "done", result: text("the needle") });

test("old output is still found when it takes a while to come", async () => {
  const kinds = turnsAfter(cutOutput);
  const { tab } = await opens(kinds);
  await tab.run(holdsSteps);
  await finds(tab, "needle", [{ seq: 3, count: 1 }], kinds.length);
  await tab.until("return posted.some((said) => said.call === 'needStep' && said.seq === 3)");
  await tab.run("document.querySelector('.scroll').dispatchEvent(new Event('scroll'))");
  await tab.until(`return !document.querySelector('[data-step="ran"]')`);
  await tab.run(`meh.hear({ tell: "step", seq: 3, step: ${wholeStep} }); ${atRest}`);
  const { says, here, isSeen } = await sees(tab);
  assert.deepEqual({ says, here, isSeen }, { says: "1 of 1", here: "needle", isSeen: true });
  assert.deepEqual(tab.errors, []);
});

test("output that comes late doesn't take you away from a message you jumped to", async () => {
  const kinds = turnsAfter(cutOutput);
  const { tab } = await opens(kinds);
  await tab.run(holdsSteps);
  await finds(tab, "needle", [{ seq: 3, count: 1 }], kinds.length);
  await tab.until("return posted.some((said) => said.call === 'needStep' && said.seq === 3)");
  await tab.run(`meh.hear({ tell: "find", seq: ${kinds.length - 3}, words: ["then"] }); ${atRest}`);
  const top = await tab.run<number>("return document.querySelector('.scroll').scrollTop");
  await tab.run(`meh.hear({ tell: "step", seq: 3, step: ${wholeStep} }); ${atRest}`);
  assert.equal(await tab.run("return document.querySelector('.scroll').scrollTop"), top);
  assert.deepEqual(tab.errors, []);
});

test("the matches of the words before can't be stepped through", async () => {
  const { tab } = await open();
  await begin(tab);
  await answers(tab, MATCHES);
  await type(tab, "other");
  await tab.until(`return posted.some((said) => said.call === "needMatches" && said.words === "other")`);
  await press(tab, "Enter");
  assert.ok(!(await sees(tab)).says.includes(" of "));
  await answers(tab, [MATCHES[3]!]);
  assert.equal((await sees(tab)).says, "No matches");
});

test("a question is found above its answer, and a path in what an edit opens", async () => {
  const question = `${"Long words before it. ".repeat(40)}Where is the needle?`;
  const { tab } = await opens([
    { kind: "user_message", id: "ask", device: "laptop", content: text("Go") },
    { kind: "turn_started" },
    { kind: "asked", id: "q", question, options: [] } as unknown as EventKind,
    { kind: "answered", id: "q", answer: "Here, a needle", device: "laptop" } as unknown as EventKind,
    { kind: "step", id: "edited", action: "edit", subject: "src/prefix/a.ts", status: "done", files: [{ path: "src/prefix/a.ts", added: 1, removed: 1 }], result: text("@@ -1,1 +1,1 @@\n-1\n+2\n") },
    { kind: "turn_finished", outcome: "finished", usage },
  ]);
  await finds(tab, "needle", [{ seq: 3, count: 1 }, { seq: 4, count: 1 }], 6);
  assert.equal((await sees(tab)).says, "2 of 2");
  await press(tab, "Enter");
  const first = await sees(tab);
  assert.deepEqual([first.says, first.here, first.isSeen], ["1 of 2", "needle", true]);
  await type(tab, "prefix");
  await answers(tab, [{ seq: 5, count: 1 }], { through: 6 });
  assert.equal((await sees(tab)).here, "prefix");
  assert.deepEqual(tab.errors, []);
});

test("output behind a widget and a cut is opened", async () => {
  const { tab } = await opens(turnsAfter(cutOutput, 1));
  const printed = Array.from({ length: 31 }, (_, i) => (i === 0 ? "the needle" : `line ${i}`)).join("\n");
  await tab.run(`steps[3] = ${JSON.stringify({ id: "ran", action: "run", subject: "cat hay", status: "done", result: text(printed) })};
    widgets[3] = { title: "Hay", blocks: [{ block: "facts", rows: [["Release", "0.4.2"]] }] };`);
  await finds(tab, "needle", [{ seq: 3, count: 1 }], 8);
  await tab.until("return !!CSS.highlights.get('current-match')");
  const { says, here, isSeen } = await sees(tab);
  assert.deepEqual({ says, here, isSeen }, { says: "1 of 1", here: "needle", isSeen: true });
  assert.deepEqual(tab.errors, []);
});

test("words over two lines of a message are found", async () => {
  const { tab } = await opens([{ kind: "user_message", id: "ask", device: "laptop", content: text("line one\nline two") }]);
  await finds(tab, "one line", [{ seq: 1, count: 1 }], 1);
  assert.equal((await sees(tab)).says, "1 of 1");
});

test("very many matches in one message don't stop it", async () => {
  const { tab } = await opens([{ kind: "user_message", id: "ask", device: "laptop", content: text("x".repeat(140_000)) }]);
  await finds(tab, "x", [{ seq: 1, count: 140_000 }], 1);
  assert.match((await sees(tab)).says, / of 140000$/);
  assert.deepEqual(tab.errors, []);
});

test("very many matches that aren't shown are passed over", async () => {
  const { tab } = await opens([
    { kind: "user_message", id: "ask", device: "laptop", content: text("needle") },
    ...Array.from({ length: 3000 }, (): EventKind => ({ kind: "turn_started" })),
  ]);
  await finds(tab, "needle", Array.from({ length: 3001 }, (_, i) => ({ seq: i + 1, count: 1 })), 3001);
  assert.equal((await sees(tab)).says, "1 of 1");
  assert.deepEqual(tab.errors, []);
});

test("closing it leaves you where you are and stops nothing", async () => {
  const { tab } = await open();
  await begin(tab);
  await answers(tab, MATCHES);
  await press(tab, "Enter");
  const top = await tab.run<number>("return document.querySelector('.log').getBoundingClientRect().top");
  await press(tab, "Escape");
  assert.equal(await tab.run("return document.querySelector('.log').getBoundingClientRect().top"), top);
  assert.equal(await tab.run("return document.querySelector('.find').hidden && !CSS.highlights.has('match') && !CSS.highlights.has('current-match')"), true);
  const said = (await calls(tab)).map(({ call }) => call);
  assert.ok(!said.includes("key") && !said.includes("interrupt"), said.join());
  assert.deepEqual(tab.errors, []);
});

test("a new message raises the count and doesn't move you", async () => {
  const { tab, scene } = await open();
  await begin(tab);
  await answers(tab, MATCHES);
  const top = await tab.run<number>("return document.querySelector('.scroll').scrollTop");
  const seq = scene.events.length + 1;
  const event = { seq, at_ms: NOW + 100, kind: "user_message", id: "more", device: "laptop", content: text("Another needle") };
  await tab.run(`meh.hear({ tell: "append", event: ${JSON.stringify(event)}, summary: ${JSON.stringify({ ...scene.summary, seq })} }); ${atRest}`);
  await tab.until(`return posted.some((said) => said.call === "needMatches" && said.after === ${at(told.length)})`);
  await answers(tab, [{ seq, count: 1 }], { through: seq });
  assert.equal((await sees(tab)).says, "5 of 6");
  assert.equal(await tab.run("return document.querySelector('.scroll').scrollTop"), top);
  assert.deepEqual(tab.errors, []);
});

test("nothing found, a match that isn't shown, and a search of only what's loaded", async () => {
  const { tab } = await open();
  await begin(tab);
  await answers(tab, []);
  assert.equal((await sees(tab)).says, "No matches");
  await type(tab, "needl");
  await answers(tab, [{ seq: at(2), count: 3 }, MATCHES[3]!], { note: "Only loaded messages were searched." });
  assert.equal((await sees(tab)).says, "5 of 5");
  assert.equal(await tab.run("return document.querySelector('.find-note').textContent"), "Only loaded messages were searched.");
  await press(tab, "Enter");
  await press(tab, "Enter");
  assert.equal((await sees(tab)).says, "2 of 2", "the turn's start has no words of its own");
  assert.deepEqual(tab.errors, []);
});

test("all threads are searched with the words typed here", async () => {
  const { tab } = await open();
  await begin(tab);
  await tab.run("document.querySelector('.find-everywhere').click()");
  await press(tab, "k", process.platform === "darwin" ? { metaKey: true } : { ctrlKey: true });
  const asked = (await calls(tab)).filter(({ call }) => call === "searchThreads");
  assert.deepEqual(asked.map((said) => "words" in said && said.words), ["needle", "needle"]);
});

test("on a phone the app has the bar, and hears what to say in it", async () => {
  const { tab } = await open({ platform: "mobile", width: 390, height: 800 });
  await tab.run(`meh.hear({ tell: "findWords", words: "needle" }); ${atRest}`);
  await answers(tab, MATCHES);
  await tab.run(`meh.hear({ tell: "findStep", older: true }); ${atRest}`);
  const told = (await calls(tab)).flatMap((said) => (said.call === "finding" ? [said.finding] : []));
  assert.deepEqual(told.at(-1), { words: "needle", says: "4 of 5", can_step: true, note: null });
  assert.equal(await tab.run("return document.querySelector('.find').hidden"), true);
  await tab.run(`meh.hear({ tell: "findWords", words: null }); ${atRest}`);
  assert.equal(await tab.run("return CSS.highlights.has('match')"), false);
  assert.deepEqual(tab.errors, []);
});
