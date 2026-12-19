import assert from "node:assert/strict";
import { test } from "node:test";
import { BUDGETS, USUALLY, inChrome, over } from "./bench.ts";

const SLOWEST_COMPUTER = 8;

test("long threads open and go on fast, even on a slow computer", async () => {
  const measured = await inChrome("bench?short");
  assert.deepEqual(over(measured, SLOWEST_COMPUTER, USUALLY), []);
  assert.ok(measured.elements < BUDGETS.elements && measured.opens.every((one) => one.elements < BUDGETS.elements));
});
