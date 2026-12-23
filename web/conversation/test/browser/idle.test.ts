import assert from "node:assert/strict";
import { test } from "node:test";
import { hostForTests, teller } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

test("nothing ticks when nothing runs", async () => {
  const { tab, scene } = await host.open("finished", { ticks: true });
  await tab.run(atRest);
  assert.deepEqual(await tab.run("return waitingFor()"), []);
  assert.deepEqual(await tab.run("return document.getAnimations().map((a) => a.animationName)"), []);
  await teller(tab, scene)({ kind: "turn_started" });
  await tab.until("return /^Working for [1-9]\\d*s$/.test(document.querySelector('.turn:last-child .fold').innerText)");
});
