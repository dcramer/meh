import assert from "node:assert/strict";
import { test } from "node:test";
import { type BlockKind, startsGroup } from "../src/block-spacing.ts";

const starts = (...kinds: BlockKind[]) => kinds.filter((kind, i) => startsGroup(kind, kinds[i - 1] ?? null));

test("what someone said, and the first thing after it, each start a group", () => {
  assert.deepEqual(starts("message", "detail", "detail", "answer", "detail"), ["message", "detail", "answer"]);
  assert.deepEqual(starts("message", "message", "results", "answer"), ["message", "message", "results", "answer"]);
});

test("what belongs to the thing above it starts none", () => {
  assert.deepEqual(starts("detail", "detail"), []);
  assert.deepEqual(starts("answer", "detail", "detail"), ["answer"]);
});

test("requests that wait together are one group", () => {
  assert.deepEqual(starts("detail", "request", "request", "detail"), ["request"]);
});
