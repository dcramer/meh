import assert from "node:assert/strict";
import { test } from "node:test";
import { OVER, WORKING } from "../../dev/scenes.ts";
import { many, script } from "../../dev/script.ts";
import { hostForTests } from "./host.ts";

const host = hostForTests();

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
      if (i > 5 && one.event?.kind === "step" && (height < before - 0.5 || height > before + 60)) wrong.push(i + " took " + (height - before) + " px");
      before = height;
    }
    return { wrong };`);
  assert.deepEqual(found.wrong, []);
  assert.equal(await tab.run("return document.querySelectorAll('.turn:last-child :is(.did, .now-line)').length"), 0);
  assert.match(await tab.run("return document.querySelector('.turn:last-child').innerText"), /Worked for [^]*Every module is on the new guard, and all tests pass\./);
  assert.deepEqual(tab.errors, []);
});

test("a running step's time doesn't move the page", async () => {
  const before = many(3, Date.now());
  const { tab } = await host.open("long", { edit: (scene) => Object.assign(scene, before) });
  const [without, withTime] = await tab.run<[[boolean, number], [boolean, number]]>(`
    const summary = ${JSON.stringify({ ...before.summary, now: WORKING.now })};
    let seq = ${before.events.length};
    const append = (event, at_ms) => meh.hear({ tell: "append", event: { seq: ++seq, at_ms, ...event }, summary: { ...summary, seq } });
    const height = async () => {
      await new Promise(requestAnimationFrame);
      const line = document.querySelector(".now-line");
      return [line.querySelector(".took").textContent !== "", line.getBoundingClientRect().height];
    };
    const step = (id) => ({ kind: "step", id, action: "edit", subject: "/home/you/src/guard.rs", status: "running" });
    append({ kind: "turn_started" }, Date.now());
    append(step("new"), Date.now() + 60_000);
    const without = await height();
    append({ ...step("new"), status: "done" }, Date.now());
    append(step("old"), Date.now() - 5_000);
    return [without, await height()];`);
  assert.deepEqual([without[0], withTime[0]], [false, true]);
  assert.equal(withTime[1], without[1]);
});
