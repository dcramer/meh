import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { many } from "../../dev/script.ts";
import type { Event, EventKind } from "../../src/proto.ts";
import type { Tab } from "./chrome.ts";
import { start } from "./host.ts";
import { atRest } from "./rest.ts";

let host: Awaited<ReturnType<typeof start>>;
before(async () => void (host = await start()));
after(() => host.close());

const usage = { input: 0, output: 0, cache_read: 0, cache_write: 0 };
const text = (words: string) => [{ type: "text" as const, text: words }];
const filler = "A line that says nothing much.\n\n".repeat(40);
const folded = "<details><summary>Log</summary>\n\n<details><summary>Errors</summary>\n\nIt timed out on SQLx.\n\n</details>\n</details>";
const told: EventKind[] = [
  { kind: "user_message", id: "asked", device: "laptop", content: text(`${filler}Look at the **refresh token** too.\n\n${filler}`) },
  { kind: "turn_started" },
  { kind: "agent_message", id: "looking", content: text("Looking.") },
  { kind: "step", id: "one", action: "read", subject: "due.rs", status: "done" },
  { kind: "step", id: "two", action: "run", subject: "cargo test refresh_token", status: "done" },
  { kind: "agent_message", id: "answer", content: text(`${filler}- The Refresh Token is shared.\n- The rest isn't.\n\n${filler}${folded}`) },
  { kind: "turn_finished", outcome: "finished", usage },
];

const SEQ_BEFORE = many(3, 0).events.length;

const open = () => host.open("long", {
  edit: (scene) => {
    const { events, summary } = many(3, Date.now());
    const more: Event[] = told.map((kind, i) => ({ seq: SEQ_BEFORE + i + 1, at_ms: Date.now(), ...kind }));
    const after = many(3, Date.now()).events.map((event) => ({ ...event, seq: event.seq + SEQ_BEFORE + told.length }));
    const all = [...events, ...more, ...after];
    Object.assign(scene, { events: all, summary: { ...summary, seq: all.length } });
  },
});

const find = (tab: Tab, at: number, words: string[]) => tab.run<{ marked: string[]; inView: boolean }>(`
  meh.hear({ tell: "find", seq: ${SEQ_BEFORE + at}, words: ${JSON.stringify(words)} });
  ${atRest}
  const ranges = [...(CSS.highlights.get("found") ?? [])];
  const box = document.querySelector(".scroll").getBoundingClientRect();
  const inView = ranges.some((range) => {
    const { top, bottom, height } = range.getBoundingClientRect();
    return height > 0 && top > box.top && bottom < box.top + box.height / 2;
  });
  return { marked: ranges.map(String), inView };`);

test("a found line is in view with its words marked, wherever it was hidden", async () => {
  const { tab } = await open();
  assert.deepEqual(await find(tab, 6, ["refresh", "token"]), { marked: ["Refresh", "Token"], inView: true }, "in a long answer");
  assert.deepEqual(await find(tab, 1, ["refresh", "token"]), { marked: ["refresh", "token"], inView: true }, "in a message that was cut");
  assert.deepEqual(await find(tab, 6, ["sqlx"]), { marked: ["SQLx"], inView: true }, "in a fold inside another");
  const step = await find(tab, 5, ["refresh"]);
  assert.ok(step.inView && step.marked.length >= 1, "in work that was folded");
  await tab.run("document.body.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))");
  assert.equal(await tab.run("return CSS.highlights.has('found')"), false, "until you press something");
  assert.deepEqual(tab.errors, []);
});

test("a line that isn't here yet is shown once it comes", async () => {
  const { tab, scene } = await open();
  const seq = scene.events.length + 1;
  const event = { seq, at_ms: Date.now(), kind: "note", text: "Bump sqlx" };
  await tab.run(`meh.hear({ tell: "find", seq: ${seq}, words: ["sqlx"] }); ${atRest}`);
  assert.equal(await tab.run("return CSS.highlights.has('found')"), false);
  await tab.run(`meh.hear({ tell: "append", event: ${JSON.stringify(event)}, summary: ${JSON.stringify({ ...scene.summary, seq })} }); ${atRest}`);
  assert.equal(await tab.run("return String([...CSS.highlights.get('found')][0])"), "sqlx");
  assert.deepEqual(tab.errors, []);
});
