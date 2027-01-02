import assert from "node:assert/strict";
import { test } from "node:test";
import type { EventKind } from "../../src/proto.ts";
import { NOW, hostForTests } from "./host.ts";

const host = hostForTests();

const usage = { input: 0, output: 0, cache_read: 0, cache_write: 0 };
const text = (words: string) => [{ type: "text" as const, text: words }];
const told: EventKind[] = [
  { kind: "user_message", id: "asked", device: "laptop", content: text("Rename the settings module.") },
  { kind: "turn_started" },
  { kind: "step", id: "one", action: "read", subject: "settings.rs", status: "done" },
  { kind: "agent_message", id: "answer", content: text("It has a new name.\n\n1. One file was never used.\n2. Another had two copies.\n\nThat is all there was.") },
  { kind: "turn_finished", outcome: "finished", usage },
];

test("a triple-click marks its paragraph, and no gap that WebKit fills between blocks", async () => {
  const { tab } = await host.open("finished", {
    edit: (scene) => {
      const events = told.map((kind, i) => ({ seq: i + 1, at_ms: NOW, ...kind }));
      Object.assign(scene, { events, made: [], summary: { ...scene.summary, seq: events.length } });
    },
  });
  for (const [paragraph, words] of [
    [".you p", "Rename the settings module."],
    [".agent .md > p", "It has a new name."],
    [".agent li p", "One file was never used."],
    [".agent .md > p:last-child", "That is all there was."],
  ] as const) {
    await tab.tripleClick(paragraph);
    const seen = await tab.run<{ selected: string; isMarked: boolean; filled: string[] }>(`
      const paragraph = document.querySelector(${JSON.stringify(paragraph)});
      const isMarked = (node) => getComputedStyle(node, "::selection").backgroundColor !== "rgba(0, 0, 0, 0)";
      const { startContainer, endContainer } = getSelection().getRangeAt(0);
      const around = new Set();
      for (const end of [startContainer, endContainer]) {
        for (let node = end.parentElement; node?.closest(".scroll"); node = node.parentElement) around.add(node);
      }
      const holdsBlocks = (node) => getComputedStyle(node).display === "block" && !node.matches("p");
      return {
        selected: String(getSelection()).trim(),
        isMarked: isMarked(paragraph),
        filled: [...around].filter((node) => holdsBlocks(node) && isMarked(node)).map((node) => node.className || node.localName),
      };`);
    assert.deepEqual(seen, { selected: words, isMarked: true, filled: [] }, paragraph);
  }
  assert.deepEqual(tab.errors, []);
});

for (const [scene, container, words] of [
  ["answered", ".wide", "th, td"],
  ["everything", ".plot", "text"],
  ["everything", ".plot svg", "text"],
  ["permissionWithoutNote", ".permissions", "p"],
  ["permissionArtifact", ".permission-words", "p"],
  ["waitingMany", ".waits", "span"],
] as const) {
  test(`a selection over ${container} marks its words, and not the space around them`, async () => {
    const { tab } = await host.open(scene);
    await tab.until(`return !!document.querySelector(${JSON.stringify(`${container} :is(${words})`)})`);
    const marked = await tab.run<{ space: boolean[]; words: boolean[] }>(`
      const isMarked = (node) => getComputedStyle(node, "::selection").backgroundColor !== "rgba(0, 0, 0, 0)";
      const areMarked = (selector) => [...new Set([...document.querySelectorAll(selector)].map(isMarked))];
      return { space: areMarked(${JSON.stringify(container)}), words: areMarked(${JSON.stringify(`${container} :is(${words})`)}) };`);
    assert.deepEqual(marked, { space: [false], words: [true] });
  });
}
