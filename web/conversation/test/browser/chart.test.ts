import assert from "node:assert/strict";
import { test } from "node:test";
import type { Chart } from "../../src/cards/chart.ts";
import type { Block } from "../../src/proto.ts";
import { hostForTests } from "./host.ts";

const host = hostForTests();

test("chart hatching respects gaps, signed bar ends and the active value", async () => {
  const card = (type: Chart["type"], labels: string[], ...series: (number | null)[][]): Block => ({
    type: "resource", uri: `meh://shown/${labels[0]}`, mime: "application/vnd.meh.chart+json",
    data: { text: JSON.stringify({ type, labels, series: series.map((values, i) => ({ name: String(i), values })) }) },
  });
  const { tab } = await host.open("finished", {
    height: 1200,
    edit(scene) {
      scene.events = [{ seq: 1, at_ms: 0, kind: "shown", by: "show", content: [
        card("line", ["A", "B", "C", "D", "E"], [4, 3, null, 4, 2], [1, 2, 3, 2, 1]),
        card("bar", ["Loss", "Gain"], [-2, 2]),
        card("bar", ["Long label ".repeat(8), "Short"], [2, 1]),
      ] }];
    },
  });
  await tab.until("return document.querySelector('.plot mask') && !!document.querySelector('[data-at]')");
  assert.deepEqual(await tab.run(`
    const line = document.querySelector(".plot svg");
    line.focus();
    const start = line.querySelector(".line-mark").getPointAtLength(0).x;
    return [...line.querySelectorAll("mask rect")].map(rect => {
      const {a, d, e} = rect.transform.baseVal.getItem(0).matrix;
      return [Math.round((e - start) / a), d];
    });
  `), [[0, 76], [3, 76]]);
  assert.equal(await tab.run(`
    const line = document.querySelector(".plot svg");
    return line.querySelector("rect[mask]").nextElementSibling === line.querySelector(".hair");
  `), true);
  await tab.key("ArrowRight");
  assert.equal(await tab.run('return document.querySelector(".tip p").textContent'), "A");
  await tab.pointAt("[data-at]");
  assert.deepEqual(await tab.run(`
    const bars = document.querySelectorAll("[data-at]");
    return [...bars].map(bar => {
      const {left, width, top, bottom} = bar.getBoundingClientRect();
      const capped = y => document.elementFromPoint(left + width / 2, y) === bar.lastChild;
      return [bar.classList.contains("on"), capped(top + 1), capped(bottom - 1), capped((top + bottom) / 2)];
    });
  `), [[true, false, true, false], [false, true, false, false]]);
  assert.deepEqual(await tab.run(`
    const row = document.querySelector(".bar-line svg");
    const {right, top, height} = row.getBoundingClientRect();
    return [1, 3].map(dx => document.elementFromPoint(right - dx, top + height / 2) === row.lastChild);
  `), [true, false]);
  await tab.close();
});
