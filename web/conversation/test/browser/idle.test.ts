import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { sleep } from "./chrome.ts";
import { start, teller } from "./host.ts";

let host: Awaited<ReturnType<typeof start>>;
before(async () => void (host = await start()));
after(() => host.close());

test("nothing ticks when nothing runs", async () => {
  const { tab, scene } = await host.open("finished");
  await sleep(1500);
  await tab.run(`
    window.timers = 0;
    for (const name of ["setTimeout", "setInterval", "requestAnimationFrame"]) { const real = window[name]; window[name] = (...args) => { timers++; return real(...args) } }`);
  await sleep(2500);
  assert.equal(await tab.run("return timers"), 0);
  assert.deepEqual(await tab.run("return document.getAnimations().map((a) => a.animationName)"), []);
  await teller(tab, scene)({ kind: "turn_started" }, { running: true });
  await sleep(2300);
  assert.match(await tab.run("return document.querySelector('.turn:last-child .now-line').innerText"), /^Working for [12]s\.$/);
});
