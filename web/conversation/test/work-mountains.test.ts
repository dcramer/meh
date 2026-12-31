import assert from "node:assert/strict";
import { test } from "node:test";
import { activity } from "../src/work-mountains.ts";
import { stretches } from "../src/items.ts";
import { finished, log, reduced, started, step, you } from "./log-of.ts";

test("a tool stays in its original interval after completion, alongside its helper's work", () => {
  const events = log(you("1"), started, step("a", "run", "build", { status: "running" }),
    step("b", "read", "file", { helper: "a" }), step("a", "run", "build"), finished);
  const turn = reduced(events.map((event, i) => ({ ...event, at_ms: [0, 10, 12, 21_000, 50_000, 53_000][i]! }))).all[0]!;
  const stretch = stretches(turn)[0]!;
  const groups = [...stretch.work].filter((item) => item.is === "steps");
  const { bins, span } = activity(groups, stretch.fromMs);
  assert.equal(span, 10000);
  assert.deepEqual(bins.map(({ calls, last }) => [calls, last?.subject]), [[1, "build"], [0, undefined], [1, "file"]]);
  assert.equal(bins[0]!.last?.status, "done");
  assert.equal(activity(groups, 20000).bins[0]!.calls, 2);
});

test("a long gap costs at most ten intervals and never drops a call", () => {
  const events = log(you("1"), started, step("a", "read", "first"), step("b", "edit", "second"), finished);
  const turn = reduced(events.map((event, i) => ({ ...event, at_ms: i < 3 ? i : 86_400_000 + i }))).all[0]!;
  const { bins } = activity(turn.items.filter((item) => item.is === "steps"), 0);
  assert.ok(bins.length <= 10);
  assert.equal(bins[0]!.calls, 1);
  assert.equal(bins.at(-1)!.last?.subject, "second");
});
