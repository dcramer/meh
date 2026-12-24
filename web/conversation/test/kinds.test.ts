import assert from "node:assert/strict";
import { test } from "node:test";
import examples from "../../../crates/meh-proto/tests/cards.json" with { type: "json" };
import { kindOfFile } from "../src/cards/kinds.ts";

test("each file is the kind that meh says too", () => {
  for (const { type, uri, is_words, kind } of examples) assert.equal(kindOfFile(type, uri, is_words), kind, `${type} ${uri}`);
});
