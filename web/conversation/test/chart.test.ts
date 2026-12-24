import assert from "node:assert/strict";
import { test } from "node:test";
import { linePath, readChart, ticks } from "../src/cards/chart.ts";

test("axis numbers are round and cover the values", () => {
  assert.deepEqual(ticks(0, 43), [0, 20, 40, 60]);
  assert.deepEqual(ticks(0, 1.4), [0, 0.5, 1, 1.5]);
  assert.deepEqual(ticks(-3, 7), [-5, -2.5, 0, 2.5, 5, 7.5]);
  assert.deepEqual(ticks(0, 0.3).at(-1), 0.3);
  assert.ok(ticks(5, 5).length > 1, "one value still has an axis");
});

test("what isn't a chart is shown as what it is", () => {
  const good = { type: "bar", labels: ["a", 2], series: [{ name: "x", values: [1, null] }] };
  assert.deepEqual(readChart(good)?.labels, ["a", "2"]);
  for (const bad of [
    null,
    [],
    { ...good, type: "pie" },
    { ...good, labels: [] },
    { ...good, series: [{ name: "x", values: [1] }] },
    { ...good, series: Array(9).fill(good.series[0]) },
  ]) {
    assert.equal(readChart(bad), null, JSON.stringify(bad));
  }
  assert.deepEqual(readChart({ ...good, series: [{ values: ["7", Infinity] }] })?.series, [{ name: "", values: [null, null] }]);
});

test("a missing value leaves a gap in the line", () => {
  assert.equal(linePath([1, 2, null, 3], (i) => i, (v) => v), "M0 1L1 2M3 3");
});
