import assert from "node:assert/strict";
import { test } from "node:test";
import { many, script } from "../../dev/script.ts";
import { NOW, hostForTests } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

test("two hundred steps move nothing you're reading under a gallery that grows, and swap nothing that's running", async (t) => {
  const { tab } = await host.open("long", { edit: (scene) => Object.assign(scene, many(3, NOW)) });
  const told = script(200);
  const before = many(3, 0).events.length;
  const found = await tab.run<{ wrong: string[]; reading: number; moved: number; open: string | null; steps: number }>(`
    const told = ${JSON.stringify(told)};
    const summary = ${JSON.stringify(many(3, NOW).summary)};
    const box = document.querySelector(".scroll");
    const wrong = [];
    const known = new Map();
    const start = box.getBoundingClientRect().top;
    let seq = ${before}, reading = null, moved = 0, steps = 0, running = null, ring = null;

    for (const [i, one] of told.entries()) {
      if (one.live) meh.hear({ tell: "live", live: one.live });
      else meh.hear({ tell: "append", event: { seq: ++seq, at_ms: Date.now(), ...one.event }, summary: { ...summary, seq } });
      await new Promise(requestAnimationFrame);
      const turn = document.querySelector(".turn:last-child");
      const what = i + " " + (one.live?.live ?? one.event.kind);

      for (const node of turn.querySelectorAll("[data-key]")) {
        const old = known.get(node.dataset.key);
        if (old && old !== node) wrong.push(what + " replaced " + node.dataset.key);
        known.set(node.dataset.key, node);
      }
      const line = turn.querySelector(".now-line");
      if (line) {
        if (running && running !== line) wrong.push(what + " replaced the status line");
        running = line;
        const now = line.querySelector(".is-running");
        if (now && ring && ring !== now) wrong.push(what + " started the ring again");
        ring = now ?? ring;
      }
      if (one.event?.kind === "step") {
        const isOpen = [...turn.querySelectorAll(".fold .act")].at(-1).getAttribute("aria-expanded") === "true";
        const now = isOpen ? !line : !/^(Thinking|Writing)/.test(line.innerText);
        if (one.event.status === "running") { steps++; if (!now) wrong.push(what + " isn't the line at the end"); }
        else if (now) wrong.push(what + " is still at the end");
        const last = isOpen && now ? turn.querySelector(".steps:last-child > li:last-child.now") : line;
        const end = [...turn.children].filter((node) => !isOpen || !node.querySelector(".plan")).at(-1);
        if (!last || !end.contains(last)) wrong.push(what + " has something under the line at the end");
      }

      if (reading) {
        for (const seen of reading) {
          const { top } = seen.node.getBoundingClientRect();
          moved = Math.max(moved, Math.abs(top - seen.top));
          if (Math.abs(top - seen.top) > 1) wrong.push(what + " moved " + seen.node.dataset.key + " by " + (top - seen.top));
          seen.top = Math.abs(top - seen.top) > 1 ? top : seen.top;
        }
      } else if (box.scrollHeight - box.scrollTop - box.clientHeight > 1) wrong.push(what + " lost the end");

      if (steps === 100 && !reading) {
        turn.querySelectorAll(".fold .act:enabled").forEach((button) => button.click());
        known.clear();
        ${atRest}
        const gallery = turn.querySelector(".entry:has(.gallery)");
        box.scrollTop += gallery.getBoundingClientRect().top - start + 20;
        ${atRest}
        reading = [...document.querySelectorAll(".turn .entry[data-key]")].map((node) => ({ node, ...node.getBoundingClientRect().toJSON() })).filter((at) => at.node !== gallery && at.bottom > start && at.top < 450);
      }
    }
    return { wrong, reading: reading.length, moved, steps, open: document.querySelector(".turn:last-child .fold .act")?.getAttribute("aria-expanded") };`);
  t.diagnostic(`${told.length} events, ${found.steps} steps, moved ${found.moved} px at most of ${found.reading} things you see`);
  assert.deepEqual(found.wrong, []);
  assert.equal(found.steps, 200);
  assert.ok(found.reading >= 3);
  assert.equal(found.open, "true");
  assert.deepEqual(tab.errors, []);
});
