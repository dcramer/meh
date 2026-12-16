import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { many, script } from "../../dev/script.ts";
import type { Event, EventKind, Summary } from "../../src/proto.ts";
import { type Tab, sleep } from "./chrome.ts";
import { calls, start } from "./host.ts";

let host: Awaited<ReturnType<typeof start>>;
before(async () => void (host = await start()));
after(() => host.close());

const frame = "await new Promise(requestAnimationFrame); await new Promise(requestAnimationFrame);";
const button = (words: string) => `[...document.querySelectorAll("button")].find((b) => b.textContent.endsWith(${JSON.stringify(words)}))`;

function teller(tab: Tab, scene: { events: Event[]; summary: Summary }) {
  let seq = scene.events.length;
  return (kind: EventKind, change: Partial<Summary> = {}) =>
    tab.run(`meh.append(${JSON.stringify({ seq: ++seq, at_ms: Date.now(), ...kind })}, ${JSON.stringify({ ...scene.summary, ...change, seq })}); ${frame}`);
}
const usage = { input: 0, output: 0, cache_read: 0, cache_write: 0 };
const finished: EventKind = { kind: "turn_finished", outcome: "finished", usage };
const said = (id: string, text: string): EventKind => ({ kind: "agent_message", id, content: [{ type: "text", text }] });

test("two hundred steps move nothing you're reading, and swap nothing that's running", async (t) => {
  const { tab } = await host.open("long", { edit: (scene) => Object.assign(scene, many(3, Date.now())) });
  const told = script(200);
  const before = many(3, 0).events.length;
  const found = await tab.run<{ wrong: string[]; reading: number; moved: number; open: string | null; steps: number }>(`
    const told = ${JSON.stringify(told)};
    const summary = ${JSON.stringify(many(3, Date.now()).summary)};
    const box = document.querySelector(".scroll");
    const wrong = [];
    const known = new Map();
    const rows = new Map();
    const start = box.getBoundingClientRect().top;
    let seq = ${before}, reading = null, moved = 0, steps = 0, running = null, ring = null;

    for (const [i, one] of told.entries()) {
      if (one.live) meh.live(one.live);
      else meh.append({ seq: ++seq, at_ms: Date.now(), ...one.event }, { ...summary, seq, running: one.event.kind !== "turn_finished" });
      await new Promise(requestAnimationFrame);
      const turn = document.querySelector(".turn:last-child");
      const what = i + " " + (one.live?.live ?? one.event.kind);

      for (const node of turn.querySelectorAll("[data-key]")) {
        const old = known.get(node.dataset.key);
        if (old && old !== node) wrong.push(what + " replaced " + node.dataset.key);
        known.set(node.dataset.key, node);
      }
      if (i === 5) [...turn.querySelectorAll(".show-work")].at(-1).click();
      const line = turn.querySelector(".work");
      if (line) {
        if (running && running !== line) wrong.push(what + " replaced the status line");
        running = line;
        const now = line.querySelector(".is-running");
        if (now && ring && ring !== now) wrong.push(what + " started the ring again");
        ring = now ?? ring;
      }
      if (one.event?.kind === "step") {
        const list = [...turn.querySelectorAll(".steps")].at(-1);
        const row = list.lastElementChild;
        if (!list) wrong.push(what + " isn't in the open work");
        else if (one.event.status === "running") { rows.set(one.event.id, row); steps++; if (!row.matches(".now")) wrong.push(what + " has no row"); }
        else if (rows.get(one.event.id) !== row) wrong.push(what + " replaced the row of its step");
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
        box.scrollTop -= 1500;
        await new Promise((r) => setTimeout(r, 200));
        reading = [...document.querySelectorAll(".turn .entry[data-key]")].map((node) => ({ node, ...node.getBoundingClientRect().toJSON() })).filter((at) => at.bottom > 0 && at.top < 450);
      }
    }
    return { wrong, reading: reading.length, moved, steps, open: document.querySelector(".turn:last-child .show-work")?.getAttribute("aria-expanded") };`);
  t.diagnostic(`${told.length} events, ${found.steps} steps, moved ${found.moved} px at most of ${found.reading} things you see`);
  assert.deepEqual(found.wrong, []);
  assert.equal(found.steps, 200);
  assert.ok(found.reading > 3);
  assert.equal(found.open, "true");
  assert.deepEqual(tab.errors, []);
});

test("two hundred steps change one line, and nothing else, until the answer", async () => {
  const { tab } = await host.open("long", { edit: (scene) => Object.assign(scene, many(3, Date.now())) });
  const told = script(200);
  const found = await tab.run<{ wrong: string[]; said: number; most: number; steps: number }>(`
    const told = ${JSON.stringify(told)};
    const summary = ${JSON.stringify(many(3, Date.now()).summary)};
    const shows = (one) => !one.live && !["step", "agent_message", "plan", "compacted", "message_edited"].includes(one.event.kind) && !one.event.queued;
    const wrong = [], sentences = new Set();
    let seq = ${many(3, 0).events.length}, before = "", most = 0;
    for (const [i, one] of told.entries()) {
      if (one.live) meh.live(one.live);
      else meh.append({ seq: ++seq, at_ms: Date.now(), ...one.event }, { ...summary, seq, running: one.event.kind !== "turn_finished" });
      await new Promise(requestAnimationFrame);
      const turn = document.querySelector(".turn:last-child");
      const latest = turn.querySelector(".latest-said");
      const what = i + " " + (one.live?.live ?? one.event.kind);
      if (latest) {
        sentences.add(latest.innerText.trim());
        if (latest.getBoundingClientRect().height > 40) wrong.push(what + " made the line taller");
      }
      const shape = [...turn.children].map((node) => [node.className, Math.round(node.getBoundingClientRect().height)].join(" ")).join();
      if (i > 5 && shape !== before && !shows(one)) wrong.push(what + " changed more than the line: " + before + " became " + shape);
      before = shape;
      most = Math.max(most, turn.children.length);
    }
    return { wrong, said: sentences.size, most, steps: document.querySelectorAll(".steps").length };`);
  assert.deepEqual(found.wrong, []);
  assert.ok(found.said > 35, `${found.said}`);
  assert.ok(found.most < 8, `${found.most}`);
  assert.equal(found.steps, 0);
  assert.match(await tab.run("return document.querySelector('.turn:last-child').innerText"), /Every module is on the new guard, and all tests pass\./);
  assert.deepEqual(tab.errors, []);
});

test("while it works you see its latest sentence, and all of it is a click away", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  const shown = (words: string) => tab.run<boolean>(`return document.querySelector(".log").innerText.includes(${JSON.stringify(words)})`);
  const latest = () => tab.run<string | undefined>("return document.querySelector('.latest-said')?.innerText.trim()");
  assert.equal(await latest(), "I'll look at how the other limits are done first.");
  assert.match(await tab.run("return document.querySelector('.work').innerText"), /^Working for 3m \d\ds, 5 steps\.\s+Show work$/);
  await tab.run(`meh.live({ live: "text", message: "m9", append: "The limiter is in. It counts per" }); ${frame}`);
  assert.equal(await latest(), "The limiter is in.");
  await tell(said("m9", "The limiter is in. It counts per IP."));
  assert.equal(await latest(), "It counts per IP.");
  assert.equal(await tab.run("return document.querySelectorAll('.agent, .steps').length"), 0);
  await tell(finished, { running: false });
  assert.equal(await latest(), undefined);
  assert.equal(await tab.run("return document.querySelector('.agent').innerText.replace(/^[\\d:]+\\s+(Copy)?\\s*/, '')"), "The limiter is in. It counts per IP.");
  assert.match(await tab.run("return document.querySelector('.work').innerText"), /^3m \d\ds\s+login\.ts \+24 −2\s+Show work$/);
  const top = await tab.run<number>("window.line = document.querySelector('.show-work'); return line.getBoundingClientRect().top");
  await tab.run(`line.click(); ${frame}`);
  assert.equal(await shown("I'll look at how the other limits"), true);
  assert.equal(await tab.run("return line.textContent"), "Hide work");
  assert.deepEqual(await tab.run("return [line.isConnected, line.getAttribute('aria-expanded')]"), [true, "true"]);
  assert.ok(Math.abs((await tab.run<number>("return line.getBoundingClientRect().top")) - top) < 1);
});

test("work that you opened stays open when the turn is over, under its answer", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  await tab.run(`${button("Show work")}.click(); ${frame}`);
  await tab.run(`[...document.querySelectorAll(".step-line")].find((b) => b.textContent.startsWith("Edited")).click(); ${frame}`);
  await tell(said("m9", "The limiter is in."));
  await tell(finished, { running: false });
  assert.equal(await tab.run("return document.querySelector('.show-work').getAttribute('aria-expanded')"), "true");
  assert.equal(await tab.run("return document.querySelectorAll('.step-line[aria-expanded=true]').length"), 1);
  assert.deepEqual(await tab.run("return [...document.querySelector('.turn').children].map((node) => node.className.replace('entry ', '').split(' ')[0]).slice(0, 3)"), ["you", "agent", "line"]);
});

test("a selection in the open work keeps itself when the turn ends", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  await tab.run(`${button("Show work")}.click(); ${frame}`);
  await tab.run("getSelection().selectAllChildren(document.querySelector('.agent .md'))");
  await tell(said("m9", "The limiter is in."));
  await tell(finished, { running: false });
  assert.equal(await tab.run("return getSelection().toString()"), "I'll look at how the other limits are done first.");
});

test("opening the work of a turn that's going keeps following it, under a line that stays", async () => {
  const { tab, scene } = await host.open("running", { height: 420 });
  const tell = teller(tab, scene);
  const gap = () => tab.run<number>("const b = document.querySelector('.scroll'); return b.scrollHeight - b.scrollTop - b.clientHeight");
  await tab.run(`${button("Show work")}.click(); ${frame}`);
  assert.ok((await gap()) <= 1);
  for (let i = 0; i < 9; i++) await tell(said(`n${i}`, "One more thing to know about it."));
  assert.ok((await gap()) <= 1);
  assert.ok((await tab.run<number>("return document.querySelector('.work').getBoundingClientRect().top - document.querySelector('.scroll').getBoundingClientRect().top")) < 2);
});

test("a reply shows at once, and a subthread is one row that opens it", async () => {
  const { tab } = await host.open("delegated");
  const turn = await tab.run<string>("return document.querySelector('.turn:last-child').innerText.replace(/\\s+/g, ' ')");
  assert.match(turn, /Splitting it into four tabs now\.[^]*Working for 2m \d\ds, 4 steps\. Show work Running npm test Started a subthread, Phone-size check\. It's running\.$/);
  assert.doesNotMatch(turn, /one long page/);
  await tab.run(`${button("Phone-size check")}.click()`);
  assert.deepEqual((await calls(tab)).map((call) => call.call === "openPanel" && call.name), ["thread"]);
});

test("a turn that had nothing for you is one quiet line, and nobody hears about it", async () => {
  const { tab } = await host.open("quiet");
  const turn = await tab.run<string>("return document.querySelector('.turn:last-child').innerText.replace(/\\s+/g, ' ').trim()");
  assert.equal(turn, "22 minutes later: checks on #482 passed. Nothing needed you. Show work");
});

test("a step opens to the end of what it printed, and all of it is a click away", async () => {
  const { tab } = await host.open("failure");
  await tab.run(`${button("Show work")}.click(); ${frame}`);
  await tab.run(`document.querySelector(".step-line").click(); ${frame}`);
  assert.equal(await tab.run("return document.querySelectorAll('.output').length"), 0);
  await tab.run(`[...document.querySelectorAll(".steps .step-line")].find((b) => b.textContent.includes("bun test")).click(); ${frame}`);
  const lines = () => tab.run<string[]>("return document.querySelector('.output .code').textContent.split('\\n')");
  const some = await lines();
  assert.deepEqual([some[0], some.length, some.at(-1)], ["$ bun test", 21, `test/build.test.ts: Cannot find module "sharp"`]);
  assert.match(await tab.run("return document.querySelector('.output').parentElement.innerText"), /^Ran bun test\. It ended with exit code 1\./);
  await tab.run(`${button("Show all 61 lines")}.click(); ${frame}`);
  assert.equal((await lines()).length, 62);
});

test("messages the agent hasn't taken wait in the tray, and can be changed there", async () => {
  const { tab, scene } = await host.open("queue");
  const tell = teller(tab, scene);
  const tray = () => tab.run<string>("const t = document.querySelector('.tray'); return t.hidden ? '' : t.innerText");
  assert.doesNotMatch(await tab.run("return document.querySelector('.log').innerText"), /on a phone/);
  assert.match(await tray(), /Claude gets these after its current step\.[^]*Also make it work on a phone\.[^]*From another thread[^]*With 1 image\./);

  await tab.run(`${button("Edit")}.click()`);
  await tab.key("x");
  await tab.send("Input.dispatchKeyEvent", { type: "rawKeyDown", key: "Escape", windowsVirtualKeyCode: 27 });
  await tab.run(`${button("Edit")}.click(); document.activeElement.value = "Make it work on a phone, too."`);
  await tab.key("Enter");
  await tab.run(`[...document.querySelectorAll("button")].filter((b) => b.textContent === "Remove")[1].click(); ${button("Stop and send")}.click()`);
  const made = (await calls(tab)).map(({ token: _t, thread: _h, ...call }) => call);
  assert.deepEqual(made, [
    { call: "editMessage", message: "q1", text: "Make it work on a phone, too." },
    { call: "removeMessage", message: "q2" },
    { call: "stopAndSend" },
  ]);
  assert.match(await tray(), /Make it work on a phone, too\./);

  await tell({ kind: "message_edited", id: "q1", content: [{ type: "text", text: "Make it work on a phone, too." }] });
  await tell({ kind: "message_removed", id: "q2" });
  assert.doesNotMatch(await tray(), /billing/);
  await tell({ kind: "delivered", messages: ["q1", "q3"] });
  assert.equal(await tray(), "");
  assert.match(await tab.run("return document.querySelector('.log').innerText"), /You, while it worked\s+Make it work on a phone, too\.[^]*It should look like this\./);
});

test("the end of the conversation clears the tray, however tall it gets", async () => {
  const { tab } = await host.open("queue");
  const clear = () => tab.run<number>("return document.querySelector('.tray').getBoundingClientRect().top - document.querySelector('.turn:last-child').lastElementChild.getBoundingClientRect().bottom");
  assert.ok((await clear()) > 0);
  await tab.run(`${button("Edit")}.click(); document.activeElement.value = "a\\nb\\nc\\nd\\ne"; document.activeElement.dispatchEvent(new Event("input")); ${frame}`);
  assert.ok((await clear()) > 0);
});

test("what you were writing isn't lost when the agent takes the message first", async () => {
  const { tab, scene } = await host.open("queue");
  await tab.run(`${button("Edit")}.click(); document.activeElement.value = "Half a thought"`);
  await teller(tab, scene)({ kind: "delivered", messages: ["q1", "q2", "q3"] });
  assert.match(await tab.run("return document.querySelector('.tray').innerText"), /The agent took this before you saved it\./);
  await tab.run(`${button("Copy and close")}.click()`);
  assert.deepEqual((await calls(tab)).map((call) => call.call === "copy" && call.text), ["Half a thought"]);
  assert.equal(await tab.run("return document.querySelector('.tray').hidden"), true);
});

test("what it waits for can be cancelled", async () => {
  const { tab, scene } = await host.open("waiting");
  assert.match(await tab.run("return document.querySelector('.waits').innerText"), /^Waiting for checks on #482, until \d\d:\d\d( tomorrow)?\. Cancel$/);
  await tab.run(`${button("Cancel")}.click()`);
  assert.deepEqual((await calls(tab)).map((call) => call.call === "cancelWait" && call.wait), ["w1"]);
  await teller(tab, scene)({ kind: "wait_over", id: "w1", end: "cancelled", note: "Stopped waiting for checks on #482." });
  assert.equal(await tab.run("return document.querySelector('.waits').hidden"), true);
  assert.match(await tab.run("return document.querySelector('.log').innerText"), /Stopped waiting for checks/);
});

test("pictures take their place before they arrive, and a click looks at them", async () => {
  const { tab } = await host.open("gallery", { height: 1700 });
  const heights = () => tab.run<number[]>("return [...document.querySelectorAll('.tile')].map((tile) => Math.round(tile.getBoundingClientRect().height))");
  const before = await heights();
  await tab.until("return [...document.querySelectorAll('.tile img')].every((image) => image.complete && image.naturalWidth)");
  await sleep(100);
  assert.deepEqual(await heights(), before);
  assert.ok(before.every((height) => height > 80 && height <= 240), `${before}`);
  assert.equal(await tab.run("return document.querySelector('.more-pictures').textContent"), "+4");

  await tab.run("window.tile = [...document.querySelectorAll('.tile')].at(-1); tile.focus(); tile.click()");
  const about = () => tab.run<string>("return document.querySelector('.viewer-about').innerText");
  assert.equal(await about(), "settings-4.png, 4 of 8, from Preview");
  await tab.key("ArrowRight");
  assert.equal(await about(), "settings-5.png, 5 of 8, from Preview");
  await tab.key("+");
  assert.equal(await tab.run("return document.querySelector('.viewer-stage').classList.contains('zoomed')"), true);
  await tab.run(`[...document.querySelectorAll(".viewer button")].filter((b) => /Copy|Save/.test(b.textContent)).forEach((b) => b.click())`);
  const asked = (await calls(tab)).filter((call) => call.call === "copyBlock" || call.call === "saveBlock");
  assert.deepEqual(asked.map((call) => [call.call, "block" in call && call.block]), [["copyBlock", { seq: 19, index: 0 }], ["saveBlock", { seq: 19, index: 0 }]]);
  await tab.key("Escape");
  assert.deepEqual(await tab.run("return [document.querySelector('.viewer').open, document.activeElement === tile]"), [false, true]);
});

test("a message has its own copy button, with the keyboard too, and a long one of yours is cut", async () => {
  const { tab } = await host.open("finished", {
    edit: (scene) => {
      const event = scene.events.find((one) => one.kind === "user_message") as { content: { text: string }[] };
      event.content[0]!.text = Array.from({ length: 40 }, (_, i) => `Line ${i + 1}`).join("\n");
    },
  });
  await tab.run("document.querySelector('.scroll').scrollTop = 0; await new Promise((r) => setTimeout(r, 100))");
  const height = "return document.querySelector('.you .words').getBoundingClientRect().height";
  assert.ok((await tab.run<number>(height)) < 320);
  await tab.run(`${button("Show all")}.click(); ${frame}`);
  assert.ok((await tab.run<number>(height)) > 900);
  await tab.run("window.copies = [...document.querySelectorAll('.when .copy')]; copies[0].click(); copies.at(-1).click()");
  const copied = (await calls(tab)).flatMap((call) => (call.call === "copy" ? [call.text] : []));
  assert.match(copied[0]!, /^Line 1\nLine 2\n[^]*Line 40$/);
  assert.match(copied[1]!, /^Refresh is now single-flight/);
  await tab.send("Emulation.setFocusEmulationEnabled", { enabled: true });
  await tab.run("copies[0].focus({ focusVisible: true }); await new Promise((r) => setTimeout(r, 300))");
  assert.equal(await tab.run("return getComputedStyle(copies[0]).opacity"), "1");
});

test("Latest counts messages and questions, and stays above what covers the page", async () => {
  const { tab, scene } = await host.open("queue");
  const tell = teller(tab, scene);
  await tab.run(`meh.inset(120); ${button("Show work")}.click(); ${frame}`);
  await tab.run("document.querySelector('.scroll').scrollTop = 0; await new Promise((r) => setTimeout(r, 100))");
  const latest = () => tab.run<string>("const b = document.querySelector('.latest'); return b.hidden ? '' : b.innerText.trim()");
  assert.equal(await latest(), "Latest");
  for (let i = 0; i < 4; i++) await tell({ kind: "step", id: `z${i}`, action: "read", subject: `z${i}`, status: "done" });
  assert.equal(await latest(), "Latest");
  await tell({ kind: "replied", id: "y1", content: [{ type: "text", text: "One." }] });
  await tell({ kind: "asked", id: "q", question: "Two?", choices: [], pick: null }, { question: "q" });
  assert.equal(await latest(), "Latest, 2 new");
  const [button_, tray] = await tab.run<{ top: number; bottom: number }[]>("return ['.latest', '.tray'].map((s) => document.querySelector(s).getBoundingClientRect().toJSON())");
  assert.ok(tray!.bottom <= 900 - 120 && button_!.bottom <= tray!.top, JSON.stringify([button_, tray]));
  await tab.run(`document.querySelector('.latest').click(); ${frame}`);
  assert.equal(await latest(), "");
  assert.ok((await tab.run<number>("return document.querySelector('.question').getBoundingClientRect().bottom")) <= tray!.top);
});

test("a link to this computer says which computer it means", async () => {
  const { tab, scene } = await host.open("finished");
  await teller(tab, scene)(said("url", "It runs at http://localhost:3000 and [here](http://127.0.0.1:8080/a). Not https://example.com."));
  const last = "return document.querySelector('.turn:last-child').innerText";
  assert.doesNotMatch(await tab.run(last), /on linux-02/);
  await tab.run("meh.place('linux-02')");
  assert.match(await tab.run(last), /http:\/\/localhost:3000 on linux-02 and here \(127\.0\.0\.1:8080 on linux-02\)\. Not https:\/\/example\.com\./);
  await tab.run("meh.place(null)");
  assert.doesNotMatch(await tab.run(last), /on linux-02/);
});

test("only turns near the window have elements, and what you left comes back as it was", async () => {
  const scene = many(800, Date.now());
  const { tab } = await host.open("long", { edit: (one) => Object.assign(one, scene) });
  const built = () => tab.run<number[]>("return [document.querySelectorAll('.turn').length, document.querySelectorAll('*').length]");
  const [turns, elements] = await built();
  assert.ok(turns! < 12 && elements! < 2000, `${turns} turns, ${elements} elements`);
  await tab.run(`${button("Show work")}; [...document.querySelectorAll(".show-work")].at(-1).click(); ${frame}`);
  await tab.run("const b = document.querySelector('.scroll'); for (let i = 0; i < 60; i++) { b.scrollTop -= 700; await new Promise(requestAnimationFrame) }");
  await sleep(100);
  const [seen] = await built();
  assert.ok(seen! < 16, `${seen} turns`);
  assert.equal(await tab.run("const at = document.elementFromPoint(500, 450).closest('.turn'); return at.classList.contains('far')"), false);
  await tab.run(`document.querySelector('.latest').click(); ${frame}`);
  assert.equal(await tab.run("return document.querySelector('.turn:last-child .show-work').getAttribute('aria-expanded')"), "true");
  assert.deepEqual(tab.errors, []);
});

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
  assert.match(await tab.run("return document.querySelector('.turn:last-child .work').innerText"), /^Working for [12]s\.$/);
});

test("a screen reader hears turns end, questions and failures, and no steps", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  const aloud = () => tab.run<string>("return document.querySelector('[role=status]').textContent");
  assert.deepEqual(await tab.run("const log = document.querySelector('.log'); return [log.getAttribute('role'), log.getAttribute('aria-label')]"), ["log", "Conversation"]);
  await tell({ kind: "step", id: "z", action: "read", subject: "z", status: "done" });
  assert.equal(await aloud(), "");
  await tell({ kind: "asked", id: "q", question: "Which one?", choices: [], pick: null }, { question: "q" });
  assert.equal(await aloud(), "Claude needs you. Which one?");
  await tell({ kind: "turn_finished", outcome: "failed", error: "It broke.", usage }, { running: false });
  assert.equal(await aloud(), "The turn failed. It broke.");
});
