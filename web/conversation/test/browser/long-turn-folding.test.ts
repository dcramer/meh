import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { OVER, WORKING } from "../../dev/scenes.ts";
import { many, script } from "../../dev/script.ts";
import { start } from "./host.ts";

let host: Awaited<ReturnType<typeof start>>;
before(async () => void (host = await start()));
after(() => host.close());

test("a step changes one line, and a turn's end folds its work above the answer", async () => {
  const { tab } = await host.open("long", { edit: (scene) => Object.assign(scene, many(3, Date.now())) });
  const told = script(200);
  const found = await tab.run<{ wrong: string[] }>(`
    const told = ${JSON.stringify(told)};
    const summary = ${JSON.stringify(many(3, Date.now()).summary)};
    const wrong = [];
    let seq = ${many(3, 0).events.length}, before = 0;
    for (const [i, one] of told.entries()) {
      if (one.live) meh.hear({ tell: "live", live: one.live });
      else meh.hear({ tell: "append", event: { seq: ++seq, at_ms: Date.now(), ...one.event }, summary: { ...summary, seq, now: one.event.kind === "turn_finished" ? ${JSON.stringify(OVER.now)} : ${JSON.stringify(WORKING.now)} } });
      await new Promise(requestAnimationFrame);
      const { height } = document.querySelector(".turn:last-child").getBoundingClientRect();
      if (i > 5 && one.event?.kind === "step" && (height < before || height > before + 60)) wrong.push(i + " took " + (height - before) + " px");
      before = height;
    }
    return { wrong };`);
  assert.deepEqual(found.wrong, []);
  assert.equal(await tab.run("return document.querySelectorAll('.turn:last-child :is(.did, .now-line)').length"), 0);
  assert.match(await tab.run("return document.querySelector('.turn:last-child').innerText"), /Worked for [^]*200 steps[^]*Every module is on the new guard, and all tests pass\./);
  assert.deepEqual(tab.errors, []);
});
