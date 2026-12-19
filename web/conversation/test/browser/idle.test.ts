import assert from "node:assert/strict";
import { test } from "node:test";
import { WORKING } from "../../dev/scenes.ts";
import { hostForTests, teller } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

test("nothing ticks when nothing runs", async () => {
  const { tab, scene } = await host.open("finished");
  await tab.run(atRest);
  assert.deepEqual(await tab.run("return waitingFor()"), []);
  assert.deepEqual(await tab.run("return document.getAnimations().map((a) => a.animationName)"), []);
  await teller(tab, scene)({ kind: "turn_started" }, WORKING);
  await tab.until("return /^Working for [1-9]\\d*s\\.$/.test(document.querySelector('.turn:last-child .now-line').innerText)");
});
