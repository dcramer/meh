import assert from "node:assert/strict";
import { test } from "node:test";
import { type Scene, scenes, shot, summaryAfter, workflowAt } from "../../dev/scenes.ts";
import { many } from "../../dev/script.ts";
import type { Event, EventKind, Made, Tell, WorkflowProgress, WorkflowStep } from "../../src/proto.ts";
import { type Tab } from "./chrome.ts";
import { NOW, calls, frame, hostForTests, teller } from "./host.ts";
import { atRest } from "./rest.ts";
import { SPACING_FAULTS, VISIBLE_GAPS, gapAbove } from "./spacing.ts";
import { finished, said, usage } from "../log-of.ts";

const host = hostForTests();

const button = (words: string) => `[...document.querySelectorAll("button")].find((b) => (b.textContent || b.title).endsWith(${JSON.stringify(words)}))`;

const unfold = `document.querySelectorAll(".turn:last-child .fold .act:enabled").forEach((button) => button.click());`;
const goingOn = `[...document.querySelectorAll(".steps > .now > .step-line")].at(-1)`;

test("while it works you see quietly what it said, what it does now and how much it did, and the steps are a click away", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  const shown = (words: string) => tab.run<boolean>(`return document.querySelector(".log").innerText.includes(${JSON.stringify(words)})`);
  const now = () => tab.run<string | undefined>("const node = [...document.querySelectorAll('.turn:last-child .fold-status')].at(-1); return node && !node.hidden ? node.innerText.replace(/\\s+/g, ' ').trim() : undefined");
  assert.equal(await shown("I'll look at how the other limits are done first."), true);
  assert.equal(await shown("Edited login.ts"), false);
  const clock = () => tab.run<string>("return document.querySelector('.fold .act').innerText.trim()");
  assert.match(await clock(), /^Working for 2m \d\ds$/);
  assert.equal(await now(), "Running a command");
  await tell({ kind: "step", id: "s2", action: "run", subject: "npm test -- login", status: "done" });
  assert.equal(await now(), "Thinking");
  await tab.run(`meh.hear({ tell: "live", live: { live: "text", message: "m9", append: "The limiter is in.\\n\\nIt counts per" } }); ${frame}`);
  assert.equal(await shown("The limiter is in."), false);
  assert.equal(await shown("I'll look at how the other limits"), true);
  assert.equal(await now(), "Writing");
  const size = () => tab.run<string>("return getComputedStyle([...document.querySelectorAll('.turn:last-child .agent .words')].at(-1)).fontSize");
  await tell(said("m9", "The limiter is in.\n\nIt counts per IP."));
  assert.deepEqual([await shown("The limiter is in."), await shown("It counts per IP."), await shown("I'll look at how the other limits")], [true, true, true]);
  assert.equal(await size(), "15px");
  await tell(finished);
  assert.equal(await now(), undefined);
  assert.deepEqual([await shown("It counts per IP."), await size()], [true, "15px"]);
  assert.match(await clock(), /^Worked for 2m \d\ds$/);
  assert.equal(await tab.run("return document.querySelector('.made').innerText.replace(/\\s+/g, ' ')"), "login.ts +24 −2 Open changes");
  const top = await tab.run<number>("window.line = document.querySelector('.fold .act'); return line.getBoundingClientRect().top");
  await tab.run(`line.click(); ${frame}`);
  assert.equal(await tab.run("return document.querySelector('.log').textContent.includes('Edited login.ts +24 −2')"), true);
  assert.deepEqual(await tab.run("return [line.isConnected, line.getAttribute('aria-expanded')]"), [true, "true"]);
  assert.ok(Math.abs((await tab.run<number>("return line.getBoundingClientRect().top")) - top) < 1);
});

test("the answer to a steer stays in place while the next update arrives", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  const steer = (id: string) => tell({ kind: "user_message", id, device: "desk", content: [{ type: "text", text: "Which tests?" }] });
  const messages = () => tab.run<string[]>(`return [...document.querySelectorAll(".turn .agent")].filter((node) => node.checkVisibility()).map((node) => node.innerText.trim())`);
  await steer("ask");
  await tell(said("answer", "The login tests."));
  await tab.run('window.direct = [...document.querySelectorAll(".turn .agent")].at(-1)');
  await tell(said("progress", "Running."));
  await tab.run(`meh.hear({ tell: "live", live: { live: "text", message: "next", append: "Checking" } }); ${frame}`);
  assert.deepEqual((await messages()).slice(-2), ["The login tests.", "Running."]);
  await tell(said("next", "Checking results."));
  assert.deepEqual((await messages()).slice(-3), ["The login tests.", "Running.", "Checking results."]);
  assert.equal(await tab.run("return direct.isConnected && !direct.matches('.past')"), true);
  await steer("again");
  assert.deepEqual((await messages()).slice(-3), ["The login tests.", "Running.", "Checking results."]);
  await tab.run(`direct.previousElementSibling.querySelector(".stamped > .stamp > .copy").click()`);
  assert.ok((await calls(tab)).some((call) => call.call === "copy" && call.text === "The login tests."));
  await tell(said("another", "Also signup."));
  await tell(said("progress2", "Almost done."));
  await tell(said("final", "All passed."));
  await tell(finished);
  assert.deepEqual((await messages()).slice(-3), ["Also signup.", "Almost done.", "All passed."]);
  assert.deepEqual(await tab.run("return [...document.querySelectorAll('.stamped + .agent')].slice(-3).map((node) => node.innerText.trim())"), ["The login tests.", "Also signup.", "All passed."]);
});

test("the plan stays above active work while the agent works through it, and goes once it's done", async () => {
  const { tab, scene } = await host.open("queue");
  const tell = teller(tab, scene);
  const plan = (last: "doing" | "done"): EventKind => ({ kind: "plan", items: [{ text: "Make a list", status: "done" }, { text: "Search it", status: last }] });
  const order = () => tab.run<string[]>("return [...document.querySelectorAll('.turn:last-child > *')].slice(-3).map((node) => node.querySelector('.plan') ? 'plan' : node.matches('.fold') ? 'work' : node.matches('.now-line') ? 'now' : node.querySelector('.md')?.innerText.trim() ?? '')");
  await tab.run("window.plan = document.querySelector('.plan')");
  assert.deepEqual((await order()).slice(-2), ["plan", "work"]);
  await tab.run(`meh.hear({ tell: "live", live: { live: "thinking", summary: "Checking the search bar" } }); ${frame}`);
  assert.deepEqual(await order(), ["plan", "work", "now"]);
  await tell(said("m8", "Next is the search."));
  assert.deepEqual((await order()).slice(-2), ["plan", "work"]);
  await tell(plan("doing"));
  assert.equal(await tab.run("return plan.isConnected && plan.children.length"), 2);
  await tell(plan("done"));
  assert.ok(!(await order()).includes("plan"));
  assert.equal(await tab.run("return document.querySelectorAll('.plan').length"), 0);
});

test("a plan that moves doesn't move what you're reading", async () => {
  const { tab, scene } = await host.open("queue", { height: 420 });
  const tell = teller(tab, scene);
  const plan = (status: "doing" | "done"): EventKind => ({ kind: "plan", items: Array.from({ length: 8 }, (_, i) => ({ text: `Part ${i + 1}`, status })) });
  await tab.run(unfold);
  for (let i = 0; i < 30; i++) await tell(said(`n${i}`, `Thing ${i} to know about it.`));
  await tab.run(`window.line = [...document.querySelectorAll(".agent")].find((node) => node.innerText.includes("Thing 2 "));
    document.querySelector(".scroll").scrollTop += line.getBoundingClientRect().top - 20; ${atRest}`);
  const top = () => tab.run<number>("return line.getBoundingClientRect().top");
  const before = await top();
  assert.equal(await tab.run("return document.querySelector('.latest').hidden"), false);
  for (const status of ["doing", "done", "doing"] as const) {
    await tell(plan(status));
    assert.ok(Math.abs((await top()) - before) < 1, status);
  }
});

test("what's running opens to its command, and closes like any other step", async () => {
  const { tab } = await host.open("running");
  assert.equal(await tab.run("return document.querySelector('.fold-status').innerText.trim()"), "Running a command");
  assert.equal(await tab.run("return document.querySelectorAll('.now-line').length"), 0);
  await tab.run(`${unfold} ${frame}`);
  assert.equal(await tab.run("return document.querySelector('.fold-status').hidden"), true);
  assert.equal(await tab.run("return document.querySelectorAll('.now-line').length"), 0, "it's in the list");
  assert.match(await tab.run(`return ${goingOn}.innerText.replace(/\\s+/g, ' ').trim()`), /^Running npm test -- login \d\ds$/);
  assert.equal(await tab.run(`return ${goingOn}.querySelector(".is-running").checkVisibility()`), true);
  await tab.run(`${goingOn}.click(); ${frame}`);
  assert.match(await tab.run("return document.querySelector('.output .code').textContent"), /^\$ npm test -- login/);
  await tab.run(`${goingOn}.click(); ${frame}`);
  assert.equal(await tab.run("return document.querySelectorAll('.output').length"), 0);
});

test("while it works, what it says comes after what it did, and nothing above that moves", async () => {
  for (const width of [1000, 360]) {
    const { tab, scene } = await host.open("running", { width, height: 3000 });
    const tell = teller(tab, scene);
    const above = () => tab.run<number[]>(`${atRest} return [...document.querySelectorAll(".turn:last-child > :not(.now-line)")].map((node) => node.getBoundingClientRect().top)`);
    const run = (id: string, status: "running" | "done"): EventKind => ({ kind: "step", id, action: "run", subject: "cargo nextest run", status });
    for (const [i, length] of [26, 8, 1].entries()) {
      for (const status of ["running", "done"] as const) {
        const before = await above();
        await tell(run(`r${i}`, status));
        assert.deepEqual(await above(), before, `${status} at ${width}`);
      }
      const before = await above();
      await tell(said(`n${i}`, Array(length).fill("One more thing.").join(" ")));
      assert.deepEqual((await above()).slice(0, before.length), before, `${length} at ${width}`);
      assert.equal(await tab.run(gapAbove(".turn:last-child .agent")), 32, `${length} at ${width}`);
    }
    const before = await above();
    await tab.run(`meh.hear({ tell: "live", live: { live: "text", message: "z", append: "It's in.\\n\\nIt counts" } })`);
    assert.deepEqual(await above(), before, `writing at ${width}`);
  }
});

test("output you opened stays when its command ends, until you close all the work", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  const outputs = () => tab.run<number>("return document.querySelectorAll('.output').length");
  await tab.run(`${unfold} ${frame}`);
  await tab.run(`${goingOn}.click(); ${frame}`);
  await tell({ kind: "step", id: "s2", action: "run", subject: "npm test -- login", status: "done" });
  await tell(said("m9", "The limiter is in."));
  await tell(finished);
  assert.equal(await outputs(), 1);
  await tab.run(`${unfold} ${frame}`);
  assert.equal(await outputs(), 0);
  assert.equal(await tab.run("return document.querySelectorAll('.turn:last-child .did').length"), 0);
});

test("a helper's work is what it does now, unless the agent does something itself", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  const now = () => tab.run<string>("return [...document.querySelectorAll('.turn:last-child .fold-status')].at(-1).innerText.trim()");
  await tell({ kind: "step", id: "h9", action: "read", subject: "src/limits.ts", status: "running", helper: "h" });
  assert.equal(await now(), "Running a command");
  await tell({ kind: "step", id: "s2", action: "run", subject: "npm test -- login", status: "done" });
  assert.equal(await now(), "A helper is reading a file");
  await tab.run(`${unfold} ${frame}`);
  const lines = () => tab.run<string[]>(`return [...document.querySelectorAll(".turn:last-child .step-line .said")].map((line) => line.textContent.trim())`);
  assert.equal((await lines())[0], "Helper: Find existing limits");
  await tab.run(`${goingOn}.click(); ${frame}`);
  assert.deepEqual((await lines()).slice(0, 5), ["Helper: Find existing limits", "Read limits.ts", "Read index.ts", "Searched for rateLimit", "Reading limits.ts"]);
});

test("while only a helper works, the end of the open list says so", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  await tab.run(`${unfold} ${frame}`);
  await tell({ kind: "step", id: "h9", action: "read", subject: "src/limits.ts", status: "running", helper: "h" });
  assert.equal(await tab.run("return document.querySelectorAll('.now-line').length"), 0);
  await tell({ kind: "step", id: "s2", action: "run", subject: "npm test -- login", status: "done" });
  assert.deepEqual(await tab.run("const last = document.querySelector('.turn:last-child').lastElementChild; return [last.innerText.trim(), last.matches('.now-line.inside')]"), ["A helper is reading a file.", true]);
});

test("a helper you opened in this turn stays open when you close an earlier one's work", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  const reads = (id: string) => tell({ kind: "step", id, action: "read", subject: `src/${id}.ts`, status: "done", helper: "h" });
  await tell({ kind: "background", tasks: [{ id: "b", subject: "Find existing limits", helper: "h" }] });
  await tell(said("m9", "The limiter is in."));
  await tell(finished);
  await tell({ kind: "user_message", id: "m10", device: "desk", content: [{ type: "text", text: "And signup?" }] });
  await tell({ kind: "turn_started" });
  await reads("a");
  const first = `document.querySelector(".fold .act").click(); ${frame}`;
  await tab.run(`${first} ${unfold} ${frame} [...document.querySelectorAll(".turn:last-child .step-line")].at(-1).click(); ${frame} ${first}`);
  await reads("b");
  assert.deepEqual(await tab.run(`return [...document.querySelectorAll(".turn:last-child .step-line")].map((line) => line.textContent.trim())`), ["Helper: Find existing limits", "Read a.ts", "Read b.ts"]);
});

const TEXT_EDGE = `
  const edge = document.querySelector(".log").getBoundingClientRect();
  const first = (node) => {
    const texts = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
    while (texts.nextNode()) if (texts.currentNode.data.trim()) break;
    const range = document.createRange();
    range.selectNodeContents(texts.currentNode);
    return Math.round(range.getClientRects()[0].left - edge.left);
  };
  const seen = (all) => [...document.querySelectorAll(all)].filter((node) => node.offsetParent);`;

test("everything you read starts on one edge or behind a mark that does, and cards end where the text does", async () => {
  for (const [name, more] of [["finished", unfold], ["queue", unfold], ["everything", ""], ["failure", `${unfold} document.querySelectorAll(".step-line").forEach((b) => b.click());`]] as const) {
    const { tab } = await host.open(name, { height: 5000 });
    await tab.run(`${more} ${frame}`);
    const found = await tab.run<{ texts: Record<string, number>; grounds: Record<string, number[]>; buttons: number[] }>(`${TEXT_EDGE}
      const texts = {}, grounds = {};
      for (const node of seen(".agent .md > p:not(:has(> code)), .act, .did > .steps > li > .step-line, .entry.line > :last-child, .agent .codebox, .card-head")) {
        if (node.textContent.trim()) texts[node.className + " " + node.textContent.trim().slice(0, 30)] = first(node) - (node.closest(".inside, .line:has(> .mark)") ? 22 : 0) - (node.closest(".codebox, .card") ? 12 : 0) - (node.matches(".card-head") ? 22 : 0);
      }
      for (const node of seen(".agent .codebox, .card, .plan, .made > .thing, .did > .steps > li > .output > .code")) {
        const { left, right } = node.getBoundingClientRect();
        grounds[node.className] = [Math.round(edge.left - left) + (node.closest(".inside") ? 22 : 0), Math.round(right - edge.right)];
      }
      const buttons = seen(".made > :not(.pr)").map((node) => Math.round(node.getBoundingClientRect().left - edge.left));
      return { texts, grounds, buttons };`);
    assert.ok(Object.keys(found.texts).length > 2, name);
    assert.deepEqual(Object.entries(found.texts).filter(([, left]) => left !== 0), [], name);
    assert.deepEqual(Object.entries(found.grounds).filter(([, sides]) => sides[0] !== 0 || sides[1] !== 0), [], name);
    assert.deepEqual(found.buttons.filter((left) => left !== 0), [], name);
  }
});

test("a step's line stays one line when it's opened", async () => {
  const { tab } = await host.open("finished", { width: 560 });
  await tab.run(`${unfold} ${frame}`);
  const row = `[...document.querySelectorAll(".steps .step-line")].find((b) => b.textContent.startsWith("Ran"))`;
  const height = `return Math.round(${row}.getBoundingClientRect().height * 100) / 100`;
  const before = await tab.run<number>(height);
  await tab.run(`${row}.click(); ${frame}`);
  assert.equal(await tab.run<number>(height), before);
});

test("the work is indented without marks, and what came after the answer isn't part of it", async () => {
  const { tab } = await host.open("finished");
  await tab.run(`${unfold} ${frame}`);
  const lines = await tab.run<[string, boolean, boolean][]>(`return [...document.querySelectorAll(".turn:last-child > .line")].map((line) => [line.textContent.trim(), line.matches(".inside"), line.querySelector(".mark").checkVisibility()])`);
  assert.deepEqual(lines, [["Started Write race test", true, false], ["Opened draft pull request #482.", false, true]]);
});

test("a pause is said once", async () => {
  const { tab } = await host.open("paused");
  assert.equal(await tab.run("return document.querySelectorAll('.is-paused').length"), 1);
  assert.equal(await tab.run("return document.querySelectorAll('.now-line').length"), 0);
});

test("following along keeps to the end", async () => {
  const { tab, scene } = await host.open("running", { height: 420 });
  const tell = teller(tab, scene);
  const gap = () => tab.run<number>("const b = document.querySelector('.scroll'); return b.scrollHeight - b.scrollTop - b.clientHeight");
  for (let i = 0; i < 9; i++) await tell(said(`n${i}`, "One more thing to know about it."));
  assert.ok((await gap()) <= 1);
  await tab.run(`${unfold} ${frame} document.querySelector(".scroll").scrollTop = 1e6; ${atRest}`);
  await tab.run(`${goingOn}.click(); ${frame}`);
  assert.ok((await gap()) <= 1);
});

test("the work before a question folds, and what comes after your answer goes under it", async () => {
  const { tab, scene } = await host.open("question");
  const tell = teller(tab, scene);
  assert.equal(await tab.run("return document.querySelectorAll('.now-line').length"), 0);
  assert.match(await tab.run("return document.querySelector('.fold').innerText"), /^Worked for 13m 00s$/);
  await tell({ kind: "answered", id: "q1", answer: "Keep the macros on 0.8 for now", device: "phone" });
  await tell({ kind: "step", id: "s9", action: "read", subject: "db.rs", status: "done" });
  const classes = await tab.run<string[]>("return [...document.querySelector('.turn').children].map((node) => ['you', 'fold', 'now-line'].find((name) => node.classList.contains(name)))");
  assert.deepEqual(classes, ["you", "fold", "you", "fold"]);
  assert.equal(await tab.run("return [...document.querySelectorAll('.fold-status')].at(-1).innerText.trim()"), "Thinking");
  assert.equal(await tab.run("return document.querySelector('.turn > .arrives').classList.contains('you')"), true);
  await tell(said("m9", "It builds."));
  await tell(finished);
  assert.match(await tab.run("return document.querySelector('.log').innerText.replace(/\\s+/g, ' ')"), /Worked for 13m 00s .*How should I handle it\?.* Keep the macros on 0\.8 for now Worked for .* \d{1,2}:\d\d(?:\s[AP]M)? It builds\. 4 files \+4 −4/);
});

test("a reply shows at once, and live subthreads stay in one unified dock that surfaces questions", async () => {
  const { tab, scene } = await host.open("delegated");
  const turn = await tab.run<string>("return document.querySelector('.turn:last-child').innerText.replace(/\\s+/g, ' ')");
  assert.match(turn, /Worked for 54s Splitting it into four tabs now\.[^]*Working for 1m \d\ds Running a command$/);
  assert.match(await tab.run("return document.querySelector('.going').innerText.replace(/\\s+/g, ' ')"), /^Phone-size check 1m ?$/);
  await now(tab, scene, "01JTHREADPHONESIZECHECK000", { state: "needs_you", is_working: false, asks: "Check tablet width too?" });
  assert.match(await tab.run("return document.querySelector('.going').innerText.replace(/\\s+/g, ' ')"), /^Phone-size check Check tablet width too\?$/);
  await tab.run(`${button("Phone-size check")}.click()`);
  assert.deepEqual((await calls(tab)).map((call) => call.call === "openPanel" && call.name), ["thread"]);
});

const rowsOf = (list: string) => `return [...document.querySelectorAll('${list} > li')].map((row) => \`\${row.querySelector('.mark [aria-label]')?.getAttribute('aria-label') ?? ''} \${row.innerText.replace(/\\s+/g, ' ')}\`.trim())`;
const now = (tab: Tab, scene: Scene, thread: string, change: object) =>
  tab.run(`meh.hear({ tell: "subthreads", thread: ${JSON.stringify(scene.thread)}, now: ${JSON.stringify({ ...scene.subthreads, [thread]: { ...scene.subthreads![thread], ...change } })} }); ${frame}`);

test("live subthreads stay in the dock, sort urgent first, and fold into Zone 1 once settled", async () => {
  const { tab, scene } = await host.open("handedOut");
  const lists = async () => [await tab.run<string[]>(rowsOf(".subthreads")), await tab.run<string[]>(rowsOf(".going"))];
  const windows = "Install on Windows 4m Installs and updates. SmartScreen warns once.";
  assert.deepEqual(await lists(), [[], ["Running Install on Linux 9m", "Running Install on macOS 9m"]]);
  const thread = "01JTHREADINSTALLLINUX00000";
  await now(tab, scene, thread, { state: "needs_you", is_working: false, asks: "Install the service too?" });
  assert.deepEqual(await lists(), [[], ["Needs you Install on Linux Install the service too?", "Running Install on macOS 9m"]]);
  assert.ok(await tab.run("return document.querySelector('.going').getBoundingClientRect().top > document.querySelector('.log').getBoundingClientRect().bottom - 1"));
  await now(tab, scene, thread, { state: "quiet", is_working: false, asks: null });
  const tell = teller(tab, scene);
  await tell({ kind: "subthread_finished", thread, title: "Install on Linux", summary: "It installs.", end: "finished" });
  assert.deepEqual(await lists(), [[], ["Running Install on macOS 9m"]]);
  await tab.run(`[...document.querySelectorAll(".fold .act")].at(-1).click(); ${frame}`);
  assert.deepEqual(await lists(), [[windows, "Install on Linux 9m It installs."], ["Running Install on macOS 9m"]]);
  await tell({ kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } });
  assert.deepEqual(await lists(), [[], ["Running Install on macOS 9m"]]);
  await tab.run(`document.querySelector(".fold .act").click(); ${frame}`);
  assert.deepEqual(await lists(), [[windows, "Install on Linux 9m It installs."], ["Running Install on macOS 9m"]]);
});

test("a long plan and many subthreads cap at four visible rows and open to the rest", async () => {
  for (const width of [1000, 360]) {
    const { tab, scene } = await host.open("crowded", { width });
    const count = (list: string) => tab.run<number>(`return document.querySelectorAll('${list} > li').length`);
    const last = (list: string) => tab.run<string>(`return document.querySelector('${list} > li:last-child').innerText.trim()`);
    assert.deepEqual([await count(".plan"), await last(".plan")], [5, "12 done, 4 more"]);
    assert.deepEqual([await count(".going"), await last(".going")], [4, "18 more"]);
    assert.match((await tab.run<string[]>(rowsOf(".going")))[0]!, /^Needs you Move payments/);
    const allNeedYou = Object.fromEntries(Object.entries(scene.subthreads!).map(([thread, one]) => [thread, { ...one, state: "needs_you" }]));
    await tab.run(`meh.hear({ tell: "subthreads", thread: ${JSON.stringify(scene.thread)}, now: ${JSON.stringify(allNeedYou)} }); ${frame}`);
    assert.deepEqual([await count(".going"), await last(".going")], [4, "18 more"]);
    assert.equal(await tab.run("return !!document.querySelector('.going > .rest .needs-you')"), true);
    for (const [list, all, closed] of [[".plan", 21, 5], [".going", 22, 4]] as const) {
      const press = `document.querySelector('${list} > .rest > button').click(); ${frame}`;
      await tab.run(press);
      assert.deepEqual([await count(list), await last(list)], [all, "Show fewer"]);
      assert.equal(await tab.run("return document.activeElement.textContent"), "Show fewer");
      await tab.run(press);
      assert.equal(await count(list), closed);
    }
    await tab.close();
  }
});

test("many results show what failed and the latest, and open to the rest", async () => {
  const { tab } = await host.open("manyResults");
  const names = () => tab.run<string[]>("return [...document.querySelectorAll('.subthreads .title')].map((title) => title.textContent.split(' ')[1])");
  const rest = "document.querySelector('.subthreads > .rest > button')";
  assert.deepEqual([await names(), await tab.run(`return ${rest}.textContent`)], [["billing", "ui", "web"], "17 more"]);
  await tab.run(`${rest}.click(); ${frame}`);
  assert.equal((await names()).length, 20);
  await tab.run(`${rest}.click(); ${frame}`);
  assert.equal((await names()).length, 3);
});

test("when more subthreads need you than are shown, the row that opens them says so", async () => {
  const { tab, scene } = await host.open("crowded");
  const all = Object.fromEntries(Object.entries(scene.subthreads!).map(([thread, one]) => [thread, { ...one, state: "needs_you" }]));
  const mark = "return document.querySelector('.going > .rest .mark [aria-label]')?.getAttribute('aria-label') ?? null";
  assert.equal(await tab.run(mark), null);
  await tab.run(`meh.hear({ tell: "subthreads", thread: ${JSON.stringify(scene.thread)}, now: ${JSON.stringify(all)} }); ${frame}`);
  assert.equal(await tab.run(mark), "Needs you");
});

test("the subthread that needs you says what it asks, beside others still going, until it's answered", async () => {
  const { tab, scene } = await host.open("needsYou");
  const rows = () => tab.run<string[]>(rowsOf(".going"));
  const badgesOf = (list: string) =>
    tab.run<string[][]>(`return [...document.querySelectorAll('${list} > li')].map((row) => [...row.querySelectorAll('.subthread-badge')].map((b) => b.getAttribute('aria-label')))`);
  const linux = "Goes on later Install on Linux AI 9m";
  assert.deepEqual(await tab.run(rowsOf(".subthreads")), []);
  await tab.run(`[...document.querySelectorAll(".fold .act")].at(-1).click(); ${frame}`);
  assert.deepEqual(await tab.run(rowsOf(".subthreads")), ["Install on Windows #491 4m Installs and updates. SmartScreen warns once."]);
  assert.deepEqual(await badgesOf(".subthreads"), [["Codex", "surface-07"]]);
  assert.equal(await tab.run("return document.querySelector('.subthreads .title').title"), "Install on Windows\nCodex · surface-07 · Pull request #491, checks failed");
  assert.deepEqual(await rows(), ["Needs you Install on macOS AI Which certificate should sign the installer?", linux]);
  assert.deepEqual(await badgesOf(".going"), [["Project: acme-installer", "Claude (Work)", "mac-mini"], ["Project: acme-installer"]]);
  assert.equal(await tab.run("return document.querySelector('.going .title').title"), "Install on macOS\nacme-installer · Claude (Work) · mac-mini");
  const change = (change: object) => now(tab, scene, "01JTHREADINSTALLMACOS00000", change);
  const flashing = () => tab.run<number>("return document.getAnimations().filter((a) => a.animationName === 'flash').length");
  assert.equal(await flashing(), 0);
  await change({ is_working: true });
  assert.match((await rows())[0]!, /^Needs you, still running Install on macOS/);
  assert.equal(await flashing(), 1, "it asked, and works on");
  await change({ is_working: false, is_away: true });
  assert.deepEqual(await rows(), ["Needs you Install on macOS AI offline Which certificate should sign the installer?", linux]);
  assert.equal(await flashing(), 0, "its device is offline");
  await change({ is_working: true, is_away: false });
  await tab.run(`meh.hear({ tell: "summary", summary: ${JSON.stringify({ ...scene.summary, away_since_ms: scene.events[0]!.at_ms })} }); ${frame}`);
  assert.equal(await flashing(), 1, "only the thread's own device is offline");
  const cutOff = { says: "Can't reach atlas", since_ms: NOW - 120_000 };
  await tab.run(`meh.hear({ tell: "summary", summary: ${JSON.stringify({ ...scene.summary, away_since_ms: scene.events[0]!.at_ms, cut_off: cutOff })} }); ${frame}`);
  assert.equal(await flashing(), 0, "it stands still since the gateway is away");
  await change({ state: "working", is_working: true, asks: null });
  assert.deepEqual(await rows(), ["Running Install on macOS AI 7m", "Goes on later Install on Linux AI 7m"]);
});

test("a subthread in a project with one of our icons shows it instead of letters", async () => {
  const { tab, scene } = await host.open("needsYou");
  const id = "01JTHREADINSTALLMACOS00000";
  const project = { name: "acme-installer", icon: { kind: "monogram", label: "AI", tint: 1, glyph: "rocket" } };
  const next = { ...scene.subthreads, [id]: { ...scene.subthreads![id], project } };
  await tab.run(`meh.hear({ tell: "subthreads", thread: ${JSON.stringify(scene.thread)}, now: ${JSON.stringify(next)} }); ${frame}`);
  const drawn = await tab.run<[string, boolean]>("const tile = document.querySelector('.going .project-tile'); return [tile.textContent, tile.querySelector('.icon.is-rocket path').getBBox().width > 12]");
  assert.deepEqual(drawn, ["", true]);
});

test("subthread cards render custom project icon images with fade contrast and fall back to monogram on error", async () => {
  const { tab, scene } = await host.open("needsYou");
  const next = {
    ...scene.subthreads,
    "01JTHREADINSTALLMACOS00000": {
      ...scene.subthreads!["01JTHREADINSTALLMACOS00000"],
      project: {
        name: "acme-installer",
        icon: {
          kind: "monogram",
          label: "AI",
          tint: 1,
          image: { sum: "demo-fading-icon", fades_on_dark: true, fades_on_light: false },
        },
      },
    },
    "01JTHREADINSTALLLINUX00000": {
      ...scene.subthreads!["01JTHREADINSTALLLINUX00000"],
      project: {
        name: "acme-installer",
        icon: {
          kind: "monogram",
          label: "AI",
          tint: 1,
          image: { sum: "missing-icon", fades_on_dark: false, fades_on_light: false },
        },
      },
    },
  };
  await tab.run(`meh.hear({ tell: "subthreads", thread: ${JSON.stringify(scene.thread)}, now: ${JSON.stringify(next)} }); ${frame}`);
  await tab.until("return document.querySelectorAll('.going .project-tile')[0]?.classList.contains('has-image') === true");
  await tab.until("return document.querySelectorAll('.going .project-tile')[1]?.querySelector('img') === null");

  const [first, second] = await tab.run<{ hasImage: boolean; fadesDark: boolean; imgSrc: string | null; labelVisible: boolean; bg: string }[]>(`
    return [...document.querySelectorAll('.going .project-tile')].map((tile) => {
      const img = tile.querySelector('img');
      const label = tile.querySelector('.project-tile-label');
      return {
        hasImage: tile.classList.contains('has-image'),
        fadesDark: tile.classList.contains('fades-dark'),
        imgSrc: img?.getAttribute('src') ?? null,
        labelVisible: label ? getComputedStyle(label).display !== 'none' : false,
        bg: getComputedStyle(tile).backgroundColor,
      };
    });
  `);
  assert.equal(first!.hasImage, true);
  assert.equal(first!.fadesDark, true);
  assert.equal(first!.imgSrc, "/icon/demo-fading-icon");
  assert.equal(first!.labelVisible, false);
  const textColor = await tab.run<string>("return getComputedStyle(document.querySelector('.going .title')).color");
  assert.equal(first!.bg, textColor, "fading icon on dark theme uses the high-contrast text backdrop");

  assert.equal(second!.hasImage, false);
  assert.equal(second!.imgSrc, null);
  assert.equal(second!.labelVisible, true, "failed icon falls back to the monogram");

  await tab.run(`document.documentElement.dataset.theme = "light"; ${frame}`);
  const lightBg = await tab.run<string>("return getComputedStyle(document.querySelector('.going .project-tile')).backgroundColor");
  assert.equal(lightBg, "rgba(0, 0, 0, 0)", "icon that only fades on dark has transparent backdrop on light theme");

  await tab.run(`window.__firstIconImg = document.querySelector('.going .project-tile img'); window.passes(60_000); ${frame}`);
  const preservedAfterTick = await tab.run<boolean>("return document.querySelector('.going .project-tile img') === window.__firstIconImg && document.querySelector('.going .project-tile').classList.contains('has-image')");
  assert.equal(preservedAfterTick, true, "elapsed-time ticks keep the icon image node intact without flashing or re-fetching");
});

test("overflow active subthreads keep custom project icons when expanded and retry failed icons on gateway reconnect", async () => {
  const { tab, scene } = await host.open("crowded");
  const ids = Object.keys(scene.subthreads!);
  const withIcons = Object.fromEntries(
    Object.entries(scene.subthreads!).map(([thread, one], index) => [
      thread,
      {
        ...one,
        state: index === 3 ? "later" : one.state,
        project: {
          name: "acme",
          icon: {
            kind: "monogram",
            label: "A",
            tint: 0,
            image: { sum: `demo-overflow-${index}`, fades_on_dark: false, fades_on_light: false },
          },
        },
      },
    ]),
  );
  await tab.run(`meh.hear({ tell: "subthreads", thread: ${JSON.stringify(scene.thread)}, now: ${JSON.stringify(withIcons)} }); ${frame}`);
  await tab.until("return [...document.querySelectorAll('.going .project-tile')].every((tile) => tile.classList.contains('has-image'))");
  await tab.run(`document.querySelector('.going > .rest > button').click(); ${frame}`);
  await tab.until("return document.querySelectorAll('.going .project-tile').length > 3 && [...document.querySelectorAll('.going .project-tile')].every((tile) => tile.classList.contains('has-image'))");

  await tab.run(`meh.hear({ tell: "summary", summary: ${JSON.stringify({ ...scene.summary, cut_off: { says: "Can't reach atlas", since_ms: NOW } })} }); ${frame}`);
  const firstId = ids[0]!;
  await tab.run(`
    meh.hear({ tell: "subthreads", thread: ${JSON.stringify(scene.thread)}, now: ${JSON.stringify({
      ...withIcons,
      [firstId]: {
        ...withIcons[firstId],
        project: { name: "retry-proj", icon: { kind: "monogram", label: "R", tint: 0, image: { sum: "missing-first", fades_on_dark: false, fades_on_light: false } } },
      },
    })} });
  `);
  const retryTile = ".going [aria-label='Project: retry-proj'] .project-tile";
  await tab.until(`return document.querySelector(${JSON.stringify(retryTile)}) !== null && document.querySelector(${JSON.stringify(`${retryTile} img`)}) === null`);
  await tab.run(`
    window.__iconRetries = 0;
    const origDesc = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, "src");
    Object.defineProperty(HTMLImageElement.prototype, "src", {
      configurable: true,
      get() { return origDesc.get.call(this); },
      set(v) {
        if (String(v).includes("missing-first")) {
          window.__iconRetries++;
          return origDesc.set.call(this, "/icon/recovered-icon");
        }
        return origDesc.set.call(this, v);
      },
    });
    meh.hear({ tell: "summary", summary: ${JSON.stringify({ ...scene.summary, cut_off: null })} });
  `);
  await tab.until(`return window.__iconRetries > 0 && document.querySelector(${JSON.stringify(retryTile)})?.classList.contains('has-image') === true`);
  const retried = await tab.run<boolean>("return window.__iconRetries === 1");
  assert.equal(retried, true, "gateway reconnect retries failed project icons");
});

test("a message from a thread names it and opens it, and stays out of the tray while queued", async () => {
  const { tab } = await host.open("messages");
  const words = (selector: string) => tab.run<string[]>(`return [...document.querySelectorAll('${selector}')].map((node) => node.innerText.replace(/\\s+/g, ' '))`);
  assert.deepEqual(await words(".theirs .from > span, .theirs .words"), ["", "From Install on macOS", "The build isn't notarized. Is that expected?"]);
  await tab.run(`${unfold} ${frame}`);
  assert.deepEqual((await words(".turn .entry.line")).slice(0, 6), ["Started Install on Windows", "Started Install on Linux", "Started Install on macOS", "Told Install on Linux, “Use the .deb, not the tarball.” meh_2.5_amd64.deb 38 MB", "Read Install on Windows", "Stopped Install on macOS"]);
  await tab.run("document.querySelector('.theirs .link').click(); document.querySelectorAll('.turn .entry.line .link')[1].click()");
  const opened = (await calls(tab)).flatMap((call) => (call.call === "openPanel" ? [call.detail] : []));
  assert.deepEqual(opened, ["01JTHREADINSTALLMACOS00000", "01JTHREADINSTALLLINUX00000"]);
  assert.deepEqual((await words(".theirs .file")).map((said) => said.trim()), ["install.log 48 KB", "Screenshot of the warning macOS shows the first time it opens.png 412 KB", "meh.dmg 42 MB"]);
  await tab.run("document.querySelector('.theirs .file').click()");
  const last = (await calls(tab)).findLast((call) => call.call === "openPanel");
  assert.deepEqual([last?.name, last?.detail], ["file", "/home/mia/.meh/files/01JTHREADRELEASE/01JPARCEL/install.log"]);
  assert.equal(await tab.run("return document.querySelector('.tray').hidden"), true);
});

test("a message from a thread lines up with the words that say which, and a long one is cut short", async () => {
  const { tab } = await host.open("heard", { width: 1000 });
  const left = (selector: string) => tab.run<number>(`return document.querySelector('${selector}').getBoundingClientRect().left`);
  assert.equal(await left(".theirs .from > .mark"), await left(".agent .md"));
  assert.equal(await left(".theirs .words"), await left(".theirs .from > .mark + span"));
  const shape = () => tab.run<[number, boolean][]>("return [...document.querySelectorAll('.theirs')].map((message) => [message.querySelector('.words').clientHeight, !!message.querySelector('.what > .link')])");
  const [short, long, picture] = await shape();
  assert.deepEqual([short![1], long![1], picture![1]], [false, true, false]);
  const shown = () => tab.run<string>("return document.querySelectorAll('.theirs .words')[1].innerText");
  assert.match(await shown(), /network is up\.\s*$/, "it ends before the code that doesn't fit, not halfway into it");
  await tab.run(`${button("Show all")}.click(); ${frame}`);
  const [, whole] = await shape();
  assert.ok(whole![0] > 200 && !whole![1], `${whole}`);
  assert.match(await shown(), /journalctl[^]*package it\.\s*$/);
});

test("a message from a thread that's barely too long isn't cut", async () => {
  const cut = async (lines: number) => {
    const { tab } = await host.open("heard", { edit: ({ events }) => {
      const event = events.find((event) => event.kind === "user_message" && event.id === "t2")!;
      if (event.kind === "user_message") event.content = [{ type: "text", text: Array.from({ length: lines }, (_, i) => `Line ${i + 1}  `).join("\n") }];
    } });
    return tab.run<boolean>("return !!document.querySelectorAll('.theirs')[1].querySelector('.what > .link')");
  };
  assert.deepEqual([await cut(8), await cut(9)], [false, true]);
});

test("a subthread's task is as large as what you read, and says who gave it", async () => {
  const { tab } = await host.open("task");
  const sizes = await tab.run<[string, string, string][]>("return [...document.querySelectorAll('.theirs, .agent')].map((entry) => [entry.className.replace(' starts-group', ''), entry.querySelector('.from > .mark + span')?.innerText.replace(/\\s+/g, ' ').trim() ?? '', getComputedStyle(entry.querySelector('.words')).fontSize])");
  assert.deepEqual(sizes, [["entry theirs task", "From Release 2.5", "15px"], ["entry agent", "", "15px"], ["entry theirs", "From Release 2.5", "14px"]]);
});

test("all the agent says is as large and bright, and everything else is quieter", async () => {
  const { tab } = await host.open("heard");
  const looks = (what: string, look: "color" | "fontSize") => tab.run<string[]>(`return [...new Set([...document.querySelectorAll("${what}")].map((node) => getComputedStyle(node).${look}))]`);
  assert.deepEqual(await looks(".agent .words", "fontSize"), ["15px"]);
  const answer = await looks(".agent .words", "color");
  assert.equal(answer.length, 1);
  for (const other of [".theirs .words", ".fold .act", ".now-line"]) assert.notDeepEqual(await looks(other, "color"), answer, other);
});

test("a card tells a subthread that failed or was stopped from one that finished", async () => {
  const { tab } = await host.open("cutShort");
  const rows = () => tab.run<string[]>(rowsOf(".subthreads"));
  assert.deepEqual(await rows(), ["Failed Install on Linux 5m Failed: No space left on device"]);
  await tab.run(`document.querySelector(".fold .act").click(); ${frame}`);
  assert.deepEqual(await rows(), ["Install on Windows 4m Installs and updates. SmartScreen warns once.", "Install on macOS 6m Stopped.", "Failed Install on Linux 5m Failed: No space left on device"]);
});

test("finished subthreads fold inside Worked for during a turn, and stay visible in lead between turns", async () => {
  const { tab } = await host.open("handedBack");
  const rows = () => tab.run<string[][]>("return [...document.querySelectorAll('.subthreads')].map((list) => [...list.querySelectorAll('.title')].map((title) => title.textContent))");
  assert.deepEqual(await rows(), [["Install on Linux"]]);
  await tab.run(`document.querySelector(".fold .act").click(); ${frame}`);
  assert.deepEqual(await rows(), [["Install on Windows", "Install on macOS"], ["Install on Linux"]]);
  await tab.run(`${button("Install on macOS")}.click()`);
  assert.deepEqual((await calls(tab)).map((call) => call.call === "openPanel" && call.detail), ["01JTHREADINSTALLMACOS00000"]);
});

test("file paths in subthread rows and messages from other threads stay plain text, while web links stay clickable", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  await tell({
    kind: "subthread_finished",
    thread: "01JCRITIC00000000000000000",
    title: "Fresh critic",
    summary: "[Report and 31 picture sheets](~/.local/share/holdouts-models/critic/report.md) and [PR](https://example.com/1) are ready.",
    end: "finished",
  });
  await tell({
    kind: "user_message",
    id: "m-foreign-links",
    device: null,
    from: { thread: "01JCRITIC00000000000000000", title: "Fresh critic" },
    content: [{ type: "text", text: "From the thread \"Fresh critic\", not the person:\n\nSee [report](~/.local/share/holdouts-models/critic/report.md) and [docs](https://example.com/docs)." }],
  });
  await tab.run(`document.querySelector(".fold .act").click(); ${atRest}`);
  const subthreadLinks = await tab.run<string[]>("return [...document.querySelectorAll('.subthread p .link')].map((node) => node.textContent)");
  assert.deepEqual(subthreadLinks, ["PR"]);
  assert.equal(await tab.run("return document.querySelector('.subthread p').textContent"), "Report and 31 picture sheets and PR are ready.");
  const foreignLinks = await tab.run<string[]>("return [...document.querySelectorAll('.theirs .words .link')].map((node) => node.textContent)");
  assert.deepEqual(foreignLinks, ["docs"]);
  assert.equal(await tab.run("return document.querySelector('.theirs .words').textContent"), "See report and docs.");
});

test("links in a shown markdown delivery open sibling files shown with it, and refuse everything else", async () => {
  const { tab, scene } = await host.open("running", { isOneBlock: true });
  await tab.run(`meh.hear({
    tell: "only",
    thread: ${JSON.stringify(scene.thread)},
    hasExpired: false,
    at: { seq: 5, index: 0 },
    block: {
      type: "resource",
      uri: "meh://shown/docs/report.md",
      mime: "text/markdown",
      data: { text: "See [Sheet 21](../21.jpg), [Missing](99.jpg), [Key](~/.ssh/id_rsa) and [Web](https://example.com)." },
    },
    path: "docs/report.md",
    beside: [
      { path: "docs/report.md", at: { seq: 5, index: 0 } },
      { path: "21.jpg", at: { seq: 5, index: 1 } },
    ],
  })`);
  await tab.run(atRest);
  const links = await tab.run<string[]>("return [...document.querySelectorAll('.prose .link')].map((node) => node.textContent)");
  assert.deepEqual(links, ["Sheet 21", "Web"]);
  await tab.run("document.querySelector('.prose .link').click()");
  const opened = (await calls(tab)).flatMap((call) => (call.call === "openPanel" ? [[call.name, call.detail]] : []));
  assert.deepEqual(opened, [["attachment", "5/1"]]);
});

test("a quiet turn keeps its lead and its last words, and folds its work", async () => {
  const { tab } = await host.open("quiet");
  const turn = await tab.run<string>("return [...document.querySelectorAll('.turn:last-child > .entry:not(.stamped)')].map((entry) => entry.innerText.trim()).join(' ')");
  assert.equal(turn, "Checks on #482 passed. Worked for 12s Checks are green; waiting on review.");
  await tab.run(`document.querySelector('.turn:last-child .fold > .act').click(); ${frame}`);
  const expanded = await tab.run<string>("return document.querySelector('.turn:last-child').innerText.replace(/\\s+/g, ' ').trim()");
  assert.ok(expanded.includes("gh pr checks 482"), expanded);
});

test("a quiet timer wake-up shows its clock icon when it worked, and nothing when it didn't", async () => {
  const { tab } = await host.open("timers");
  const icons = await tab.run<string[]>("return [...document.querySelectorAll('.fold > .mark .icon')].map((icon) => [...icon.classList].find((name) => name.startsWith('is-')))");
  assert.deepEqual(icons, ["is-wait"]);
  const folded = await tab.run<string>("return document.querySelector('.fold > .act').textContent.replace(/\\s+/g, ' ').trim()");
  assert.equal(folded, "60 minutes passed. Worked for 12s");
  assert.deepEqual(await tab.run("const last = document.querySelector('.turn:last-child'); return [last.childElementCount, last.offsetHeight]"), [0, 0]);
});

test("a step opens to the end of what it printed, and all of it is a click away", async () => {
  const { tab } = await host.open("failure");
  await tab.run(`${unfold} ${frame}`);
  await tab.run(`[...document.querySelectorAll(".steps .step-line")].find((b) => b.textContent.includes("bun test")).click(); ${frame}`);
  const lines = () => tab.run<string[]>("return document.querySelector('.output .code').textContent.split('\\n')");
  const some = await lines();
  assert.deepEqual([some[0], some.length, some.at(-1)], ["$ bun test", 21, `test/build.test.ts: Cannot find module "sharp"`]);
  assert.equal(await tab.run("return document.querySelector('.output').parentElement.querySelector('.said').textContent"), "Ran bun testExited with exit code\u00a01.");
  await tab.run(`${button("Show all 61 lines")}.click(); ${frame}`);
  assert.equal((await lines()).length, 62);
});

test("messages the agent hasn't taken wait in the tray, and can be changed there", async () => {
  const { tab, scene } = await host.open("queue");
  const tell = teller(tab, scene);
  const tray = () => tab.run<string>("const t = document.querySelector('.tray'); return t.hidden ? '' : t.innerText");
  assert.doesNotMatch(await tab.run("return document.querySelector('.log').innerText"), /on a phone/);
  assert.match(await tray(), /^Also make it work on a phone\.\s+The billing[^]*It should look like this\.\s+1 image$/);
  assert.doesNotMatch(await tray(), /tests pass/);
  assert.deepEqual(await tab.run("return [...document.querySelectorAll('.tray li > .mark')].map((mark) => mark.title)"), Array(3).fill("Claude gets this after its current step"));

  await tab.run(`${button("Edit")}.click()`);
  await tab.key("x");
  await tab.send("Input.dispatchKeyEvent", { type: "rawKeyDown", key: "Escape", windowsVirtualKeyCode: 27 });
  await tab.run(`${button("Edit")}.click(); document.activeElement.value = "Make it work on a phone, too."`);
  await tab.key("Enter");
  await tab.run(`[...document.querySelectorAll("button")].filter((b) => b.title === "Delete")[1].click(); ${button("Send all now")}.click()`);
  const made = (await calls(tab)).filter((call) => call.call !== "closable" && call.call !== "queues").map(({ token: _t, thread: _h, ...call }) => call);
  assert.deepEqual(made, [
    { call: "beginEdit", message: "q1" },
    { call: "leaveEdit", message: "q1" },
    { call: "beginEdit", message: "q1" },
    { call: "editMessage", message: "q1", text: "Make it work on a phone, too." },
    { call: "removeMessage", message: "q2" },
    { call: "interrupt", messages: ["q1", "q2", "q3"], keepsWhatRuns: true },
  ]);
  assert.match(await tray(), /Make it work on a phone, too\./, "its new words aren't there yet, so it stays");

  await tell({ kind: "message_edited", id: "q1", content: [{ type: "text", text: "Make it work on a phone, too." }] });
  await tell({ kind: "message_removed", id: "q2" });
  assert.doesNotMatch(await tray(), /billing/);
  await tell({ kind: "delivered", messages: ["q1", "q3", "q4"] });
  assert.equal(await tray(), "");
  assert.match(await tab.run("return document.querySelector('.log').innerText"), /Make it work on a phone, too\.[^]*It should look like this\.[^]*tests pass\./);
});

test("Esc cancels an edit and a warning, and leaves the agent alone", async () => {
  const { tab } = await host.open("queue");
  const heard = async (tab_: typeof tab) => (await calls(tab_)).flatMap<string | boolean>((call) => (call.call === "closable" ? [call.on] : call.call === "key" ? [call.key] : []));
  await tab.run(`${button("Edit")}.click(); document.activeElement.value = "Never mind"; document.activeElement.blur()`);
  assert.deepEqual(await heard(tab), [true]);
  await tab.key("Escape");
  assert.equal(await tab.run("return document.querySelectorAll('.tray textarea').length"), 0);
  assert.deepEqual(await heard(tab), [true, false]);

  const asked = (await host.open("question")).tab;
  await asked.run("meh.hear({ tell: 'reply', text: 'my password is hunter2hunter2' })");
  assert.equal(await asked.run("return document.querySelector('.warning').hidden"), false);
  await asked.key("Escape");
  assert.equal(await asked.run("return document.querySelector('.warning').hidden"), true);
  assert.deepEqual(await heard(asked), [true, false]);
  assert.ok(!(await calls(asked)).some((call) => call.call === "answer"));
});

test("a stopped turn goes on when you ask it to, and asks once", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  const resume = "[...document.querySelectorAll('.log button')].find((b) => b.textContent === 'Resume')";
  assert.equal(await tab.run(`return ${resume} === undefined`), true);
  await tell({ kind: "turn_finished", outcome: "interrupted", usage });
  await tab.run(`${resume}.click(); ${resume}.click()`);
  assert.deepEqual((await calls(tab)).filter((call) => call.call === "resume").length, 1);
  await tell({ kind: "user_message", id: "on", content: [{ type: "text", text: "Carry on where you left off." }], device: "phone", queued: false });
  assert.equal(await tab.run(`return ${resume} === undefined`), true);
});

test("sending now looks like a message the agent took while it worked", async () => {
  const { tab, scene } = await host.open("queue");
  const tell = teller(tab, scene);
  const log = () => tab.run<string>("return document.querySelector('main').innerText");
  const top = () => tab.run<number>("return [...document.querySelectorAll('.turn:last-child .fold')].at(-1).getBoundingClientRect().top");
  const before = await top();
  await tab.run(`${button("Send all now")}.click()`);
  await tell({ kind: "turn_finished", outcome: "interrupted", usage, goes_on: true }, { is_about_to_start: false });
  assert.equal(await top(), before);
  await tell({ kind: "turn_started" });
  assert.equal(await top(), before);
  await tell({ kind: "delivered", messages: ["q1", "q2", "q3"] });
  assert.match(await log(), /Also make it work on a phone\.[^]*Working for [^\n]+\s+Thinking$/);
  assert.doesNotMatch(await log(), /Stopped|Resume|Starting/);
});

test("sending now puts what waits in the conversation at once, and back if it can't go", async () => {
  const { tab, scene } = await host.open("queue");
  const tell = teller(tab, scene);
  const said = (where: string) => tab.run<boolean[]>(`const said = document.querySelector("${where}").innerText; return ["on a phone", "The billing", "look like this"].map((words) => said.includes(words))`);
  const isInTheTray = [[false, false, false], [true, true, true], false];
  const isInTheLog = [[true, true, true], [false, false, false], true];
  const where = async () => [await said("main"), await said(".tray"), await tab.run("return document.querySelector('.tray').hidden")];
  const press = () => tab.run(`${button("Send all now")}.click(); ${frame}`);
  assert.deepEqual(await where(), isInTheTray);
  await press();
  assert.deepEqual(await where(), isInTheLog);
  await tab.run(`meh.hear({ tell: "settled", about: "stop", message: null, ended: "refused" }); ${frame}`);
  assert.deepEqual(await where(), isInTheTray);
  await press();
  await tell({ kind: "message_held", id: "q1", held: true });
  assert.deepEqual([await said("main"), await said(".tray")], [[false, true, true], [true, false, false]]);
  await tell({ kind: "turn_finished", outcome: "interrupted", usage }, { is_about_to_start: false });
  assert.deepEqual(await where(), isInTheTray);
});

test("the page reports when the tray opens and closes", async () => {
  const { tab, scene } = await host.open("queue");
  const tell = teller(tab, scene);
  const told = async () => (await calls(tab)).flatMap((call) => (call.call === "queues" ? [call.on] : [])).at(-1);
  assert.equal(await told(), true);
  for (const id of ["q1", "q2", "q3"]) await tell({ kind: "message_removed", id });
  assert.equal(await told(), false);
});

test("queued messages left after a stop show a Send button and explain when they go", async () => {
  const { tab, scene } = await host.open("queue");
  const tell = teller(tab, scene);
  await tell({ kind: "turn_finished", outcome: "interrupted", usage }, { is_about_to_start: false });
  assert.deepEqual(
    await tab.run("return [...document.querySelectorAll('.tray li > .mark')].map((mark) => mark.title)"),
    Array(3).fill("Claude gets this when you send again"),
  );
  assert.equal(await tab.run("return [...document.querySelectorAll('.tray li:first-child button')].filter((b) => !b.hidden).map((b) => b.title).join(',')"), "Drag to move. Or press ↑ or ↓,Send,Edit,Delete");
  await tab.run(`${button("Send")}.click()`);
  assert.deepEqual(
    (await calls(tab)).flatMap((call) => (call.call === "sendNow" ? [call.message] : [])),
    ["q1"],
  );
});

test("queued messages from other threads stay out of the tray", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  await tell({ kind: "user_message", id: "a1", content: [{ type: "text", text: "Finished batch 1." }], device: null, queued: true });
  assert.equal(await tab.run("return document.querySelector('.tray').hidden"), true);
  assert.equal(await tab.run("return document.querySelectorAll('.tray li').length"), 0);
  await tell({ kind: "delivered", messages: ["a1"] });
  assert.match(await tab.run("return document.querySelector('.log').innerText"), /From another thread[^]*Finished batch 1\./);
});

const line = "document.querySelector('.tray-line')";
const isSheetOpen = (tab: Tab) => tab.run<boolean>("return document.querySelector('.tray-sheet').checkVisibility()");
const opensQueue = `${line}.click(); ${atRest}`;

test("on a phone the queue is one line, and a tap shows all of it in a sheet that moves nothing", async () => {
  const { tab, scene } = await host.open("queue", { platform: "mobile", width: 390 });
  const tell = teller(tab, scene);
  const places = () => tab.run<number[]>("return [...document.querySelectorAll('.turn > *, .tray-line')].map((node) => node.getBoundingClientRect().top)");
  assert.match(await tab.run(`return ${line}.innerText`), /^3 queued\s+Also make it work on a phone\.$/);
  assert.equal(await isSheetOpen(tab), false);
  const before = await places();
  await tab.run(opensQueue);
  assert.equal(await isSheetOpen(tab), true);
  assert.deepEqual(await places(), before);
  assert.match(await tab.run("return document.querySelector('.tray-sheet').innerText"), /^3 queued\s+Send all now\s+Also make[^]*The billing[^]*It should look like this\.\s+1 image$/);

  for (const id of ["q2", "q3"]) await tell({ kind: "message_removed", id });
  assert.match(await tab.run(`return ${line}.innerText`), /^1 queued\s+Also make it work on a phone\.$/);
  assert.equal(await tab.run("return document.querySelector('.tray-now').innerText"), "Send now");
  await tell({ kind: "delivered", messages: ["q1"] });
  assert.equal(await isSheetOpen(tab), false, "nothing's left in it");
  assert.deepEqual((await calls(tab)).flatMap((call) => (call.call === "closable" ? [call.on] : [])), [true, false]);
  assert.equal(await tab.run("return document.querySelector('.scroll').inert"), false);
});

test("the queue's sheet closes with a tap beside it, a pull down or Back", async () => {
  const { tab } = await host.open("queue", { platform: "mobile", width: 390 });
  const pull = async (y: number) => {
    await tab.fingers(".tray-sheet h2", [{ x: 0, y: 0 }], [{ x: 0, y }]);
    await tab.run(atRest);
  };
  await tab.run(opensQueue);
  await pull(30);
  assert.equal(await isSheetOpen(tab), true, "too short a pull");
  assert.equal(await tab.run("return document.querySelector('.tray-sheet').style.translate"), "");
  await pull(120);
  assert.equal(await isSheetOpen(tab), false);
  await tab.run(opensQueue);
  await tab.run("document.elementFromPoint(100, 60).click()");
  assert.equal(await isSheetOpen(tab), false);
  await tab.run(opensQueue);
  await tab.run("meh.hear({ tell: 'dismiss' })");
  assert.equal(await isSheetOpen(tab), false);
});

test("closing the queue's sheet keeps what you changed, but never deletes a message", async () => {
  for (const [words, call] of [["Make it work on a phone, too.", "editMessage"], [" ", "leaveEdit"], ["Also make it work on a phone.", "leaveEdit"]] as const) {
    const { tab } = await host.open("queue", { platform: "mobile", width: 390 });
    await tab.run(opensQueue);
    await tab.run(`${button("Edit")}.click(); ${field}.value = ${JSON.stringify(words)}; meh.hear({ tell: 'dismiss' })`);
    assert.equal(await isSheetOpen(tab), false);
    assert.deepEqual((await calls(tab)).filter((one) => ["editMessage", "leaveEdit", "removeMessage"].includes(one.call)).map((one) => one.call), [call]);
  }
});

const changes = async (tab: Tab) => (await calls(tab)).flatMap((one) => (one.call === "editMessage" ? [[one.message, one.text]] : []));

test("closing the queue's sheet saves each message you changed, and none that changed elsewhere", async () => {
  const { tab, scene } = await host.open("queue", { platform: "mobile", width: 390 });
  const tell = teller(tab, scene);
  await tab.run(opensQueue);
  await tab.run(`for (const edit of [...document.querySelectorAll(".tray [title=Edit]")]) edit.click()`);
  await tell({ kind: "message_edited", id: "q3", content: [{ type: "text", text: "Changed on a computer." }] });
  await tab.run(`const [first, second] = document.querySelectorAll(".tray textarea"); first.value = "One"; second.value = "Two"; meh.hear({ tell: 'dismiss' })`);
  assert.deepEqual(await changes(tab), [["q1", "One"], ["q2", "Two"]]);
  assert.match(await tab.run(`return ${line}.innerText`), /^3 queued\s+One$/);
  assert.equal(await isSheetOpen(tab), false);
});

test("a change that's refused after the sheet closed comes back to be seen", async () => {
  const { tab } = await host.open("queue", { platform: "mobile", width: 390 });
  await tab.run(opensQueue);
  await tab.run(`${button("Edit")}.click(); ${field}.value = "One"; meh.hear({ tell: 'dismiss' })`);
  await settle(tab, "refused");
  assert.equal(await isSheetOpen(tab), true);
  assert.deepEqual(await tab.run(`return [${field}.value, ${field}.offsetHeight >= 20]`), ["One", true]);
});

test("a long queued message you edit shows its end above the keyboard", async () => {
  const { tab } = await host.open("queue", { platform: "mobile", width: 390, height: 700 });
  await tab.run(opensQueue);
  await tab.run(`${button("Edit")}.click(); ${field}.value = "Another line.\\n".repeat(30); ${field}.dispatchEvent(new Event("input")); ${field}.setSelectionRange(999, 999)`);
  await tab.size(390, 330);
  await tab.run(atRest);
  const [end, top, bottom] = await tab.run<number[]>(`const field = ${field}; const at = field.getBoundingClientRect(); return [field.scrollHeight - field.clientHeight - field.scrollTop, at.top, at.bottom]`);
  assert.ok(end! < 2 && top! >= 0 && bottom! <= 330, JSON.stringify([end, top, bottom]));
});

test("a finger moves a queued message by its grip", async () => {
  const { tab } = await host.open("queue", { platform: "mobile", width: 390 });
  await tab.run(opensQueue);
  await tab.fingers(".tray li .grip", [{ x: 0, y: 0 }], [{ x: 0, y: 70 }]);
  assert.deepEqual(await sorts(tab), [["q1", "q3"]]);
  await tab.run("meh.hear({ tell: 'dismiss' })");
  assert.match(await tab.run(`return ${line}.innerText`), /^3 queued\s+The billing/);
});

test("a touch screen's desktop queue shows what you can do once you tap a message", async () => {
  const { tab } = await host.open("queue", { width: 390 });
  await tab.isTouched();
  await tab.size(390, 800);
  const shown = () => tab.run<boolean[]>("return [...document.querySelectorAll('.tray-actions')].map((node) => node.checkVisibility())");
  assert.deepEqual(await shown(), [false, false, false]);
  await tab.run("document.querySelector('.tray-words').click()");
  assert.deepEqual(await shown(), [true, false, false]);
});

test("a message that wasn't sent is what the queue's line is about", async () => {
  const { tab } = await host.open("queue", { platform: "mobile", width: 390 });
  await tab.run(`meh.hear({ tell: "sending", messages: [${JSON.stringify({ id: "u1", at_ms: NOW, queued: false, starts: false, goes_back: false, busy: false, held: false, waits_for: null, not_sent: "There's a newer message.", content: [{ type: "text", text: "Look here" }] })}] }); ${frame}`);
  assert.match(await tab.run(`return ${line}.innerText`), /^1 not sent\s+Look here$/);
  await tab.run(opensQueue);
  assert.equal(await tab.run("return document.querySelector('.tray-sheet h2').innerText"), "4 queued");
});

test("a turn after one that's done starts where it says so, and its message lands there", async () => {
  const { tab, scene } = await host.open("queue");
  const tell = teller(tab, scene);
  const lines = () => tab.run<[string, number][]>("return [...document.querySelectorAll('.entry.line')].filter((line) => !line.hidden).map((line) => [line.innerText.trim(), line.getBoundingClientRect().top])");
  await tell({ kind: "turn_finished", outcome: "finished", usage }, { is_about_to_start: true });
  const before = await lines();
  assert.equal(before.at(-1)![0], "Starting.");
  await tell({ kind: "turn_started" });
  assert.deepEqual(await lines(), before);
  await tell({ kind: "delivered", messages: ["q1", "q2", "q3"] });
  assert.equal(await tab.run("return [...document.querySelectorAll('.turn:last-child .fold-status')].at(-1).innerText.trim()"), "Thinking");
});

test("the end of the conversation clears the tray, however tall it gets", async () => {
  const { tab } = await host.open("queue");
  const clear = () => tab.run<number>("return document.querySelector('.tray').getBoundingClientRect().top - document.querySelector('.turn:last-child').lastElementChild.getBoundingClientRect().bottom");
  assert.ok((await clear()) > 0);
  await tab.run(`${button("Edit")}.click(); document.activeElement.value = "a\\nb\\nc\\nd\\ne"; document.activeElement.dispatchEvent(new Event("input")); ${frame}`);
  assert.ok((await clear()) > 0);
});

const waiting = "return [...document.querySelectorAll('.tray-said')].map((said) => said.textContent.split(' ')[0])";
const sorts = async (tab: Tab) => (await calls(tab)).flatMap((call) => (call.call === "moveMessage" ? [[call.message, call.before]] : []));

async function drag(tab: Tab, from: number, to: number, before = "") {
  await tab.run(atRest);
  const tops = await tab.run<{ x: number; y: number }[]>("return [...document.querySelectorAll('.tray li')].map((row) => { const at = row.getBoundingClientRect(); return { x: at.x + 60, y: at.y + 14 } })");
  const mouse = (type: string, { x, y }: { x: number; y: number }) => tab.send("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons: type === "mouseReleased" ? 0 : 1, clickCount: 1 });
  const [start, end] = [tops[from]!, tops[to]!];
  await mouse("mousePressed", start);
  for (const part of [0.3, 0.7, 1]) await mouse("mouseMoved", { x: start.x, y: start.y + (end.y - start.y) * part });
  if (before) await tab.run(before);
  await mouse("mouseReleased", end);
}

test("queued messages go in the order you drag them to, before the log says so", async () => {
  const { tab, scene } = await host.open("queue");
  const tell = teller(tab, scene);
  await drag(tab, 2, 0);
  assert.deepEqual(await tab.run(waiting), ["It", "Also", "The"]);
  await drag(tab, 0, 1);
  assert.deepEqual(await tab.run(waiting), ["Also", "It", "The"]);
  assert.deepEqual(await sorts(tab), [["q3", "q1"], ["q3", "q2"]]);
  await tell({ kind: "message_moved", id: "q3", before: "q1" });
  assert.deepEqual(await tab.run(waiting), ["Also", "It", "The"], "the second move is still on its way");
  await tell({ kind: "message_moved", id: "q3", before: "q2" });
  await tell({ kind: "message_moved", id: "q1" });
  assert.deepEqual(await tab.run(waiting), ["It", "The", "Also"], "and another device can move them too");
  await tell({ kind: "delivered", messages: ["q3", "q2", "q1"] });
  assert.match(await tab.run("return document.querySelector('.log').innerText"), /It should look like this\.[^]*The billing[^]*Also make it work/);
});

test("Esc puts a dragged message back, and so does the agent taking one", async () => {
  const { tab, scene } = await host.open("queue");
  await drag(tab, 0, 2, "return meh.hear({ tell: 'dismiss' })");
  await drag(tab, 0, 2, `const seq = ${scene.events.length + 1}; meh.hear({ tell: "append", event: { seq, at_ms: Date.now(), kind: "message_removed", id: "q2" }, summary: { ...${JSON.stringify(scene.summary)}, seq } }); ${frame}`);
  assert.deepEqual(await sorts(tab), []);
  assert.deepEqual(await tab.run(waiting), ["Also", "It"]);
  assert.equal(await tab.run("return document.querySelectorAll('.lifted, .sorting, .tray li[style*=px]').length"), 0);
  assert.deepEqual((await calls(tab)).flatMap((call) => (call.call === "closable" ? [call.on] : [])), [true, false, true, false]);
});

test("the arrow keys move a queued message, and it keeps the focus", async () => {
  const { tab } = await host.open("queue");
  await tab.run("document.querySelectorAll('.grip')[1].focus()");
  for (const key of ["ArrowUp", "ArrowUp", "ArrowDown", "ArrowDown", "ArrowDown"]) await tab.key(key);
  assert.deepEqual(await sorts(tab), [["q2", "q1"], ["q2", "q3"], ["q2", null]]);
  assert.deepEqual(await tab.run(waiting), ["Also", "It", "The"]);
  assert.match(await tab.run("return document.activeElement.closest('li').innerText"), /^The billing/);
});

test("a message that's alone, being changed or on its way can't be dragged", async () => {
  const { tab, scene } = await host.open("queue");
  await tab.run("document.querySelector('.tray [title=Edit]').click()");
  await drag(tab, 0, 2);
  const tell = teller(tab, scene);
  await tab.run("meh.hear({ tell: 'dismiss' })");
  for (const id of ["q2", "q3"]) await tell({ kind: "message_removed", id });
  assert.equal(await tab.run("return getComputedStyle(document.querySelector('.grip')).display"), "none");
  assert.deepEqual(await sorts(tab), []);
});

test("queued messages are one line each, however long", async () => {
  const { tab, scene } = await host.open("queue");
  const tell = teller(tab, scene);
  await tell({ kind: "message_edited", id: "q1", content: [{ type: "text", text: `${"One that goes on and on. ".repeat(20)}\nAnd on.` }] });
  const heights = await tab.run<number[]>("return [...document.querySelectorAll('.tray li')].map((row) => row.offsetHeight)");
  assert.equal(new Set(heights).size, 1, `${heights}`);
});

test("editing a message moves nothing, and a double click only counts once", async () => {
  const { tab } = await host.open("queue");
  const tops = () => tab.run<number[]>("return [...document.querySelectorAll('.tray li')].map((row) => row.getBoundingClientRect().top)");
  const twice = async (title: string) => {
    const { x, y } = await tab.run<{ x: number; y: number }>(`const at = document.querySelector('.tray [title="${title}"]').getBoundingClientRect(); return { x: at.x + 14, y: at.y + 14 }`);
    for (const clickCount of [1, 2]) for (const type of ["mousePressed", "mouseReleased"]) await tab.send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount });
    await tab.run(frame);
  };
  const before = await tops();
  await twice("Edit");
  assert.equal(await tab.run("return document.querySelectorAll('.tray textarea').length"), 1);
  assert.deepEqual(await tops(), before);
  await twice("Save");
  assert.equal(await tab.run("return document.querySelectorAll('.tray textarea').length"), 0);
  assert.ok(!(await calls(tab)).some((call) => call.call === "removeMessage"));
});

const row = (tab: Tab) => tab.run<string>("const row = document.querySelector('.tray li'); return [...row.querySelectorAll('.tray-actions button')].filter((b) => !b.hidden).map((b) => b.title).join() + (row.innerText.includes('Paused') ? ' Paused' : '')");
const edits = async (tab: Tab) => (await calls(tab)).flatMap(({ call }) => (["beginEdit", "leaveEdit", "editMessage", "sendNow"].includes(call) ? [call] : []));
const field = "document.querySelector('.tray textarea')";
const settle = (tab: Tab, ended: string, about = "message") => tab.run(`meh.hear({ tell: "settled", about: "${about}", message: "q1", ended: "${ended}" }); ${frame}`);

test("the page says when an edit begins and how it ends, and leaves the pausing to its thread", async () => {
  const { tab, scene } = await host.open("queue");
  const tell = teller(tab, scene);
  const edit = () => tab.run(`${button("Edit")}.click()`);
  await edit();
  await tell({ kind: "message_held", id: "q1", held: true });
  assert.equal(await row(tab), "Save,Delete");
  await tab.key("Escape");
  await tell({ kind: "message_held", id: "q1", held: false });
  assert.equal(await row(tab), "Send all now,Edit,Delete");
  await edit();
  await tell({ kind: "message_held", id: "q1", held: true });
  await tell({ kind: "message_held", id: "q1", held: false });
  await tab.key("Enter");
  assert.deepEqual(await edits(tab), ["beginEdit", "leaveEdit", "beginEdit", "editMessage"], "also with the same words, and also when it's sent from elsewhere");
  await settle(tab, "done");
  await tell({ kind: "message_held", id: "q1", held: true });
  assert.equal(await row(tab), "Send,Edit,Delete Paused");
  await tab.run(`${button("Send")}.click()`);
  assert.equal((await edits(tab)).at(-1), "sendNow");
});

test("new words stay on screen until they're taken, and come back when they aren't", async () => {
  const { tab, scene } = await host.open("queue");
  const tell = teller(tab, scene);
  const sends = async (text: string) => {
    await tab.run(`(${field} ?? (${button("Edit")}.click(), ${field})).value = ${JSON.stringify(text)}; ${button("Save")}.click(); ${frame}`);
  };
  const said = () => tab.run("return document.querySelector('.tray-said')?.innerText ?? null");
  await sends("Better");
  await tell({ kind: "message_held", id: "q1", held: true });
  assert.equal(await said(), "Better", "the pause came late");
  await settle(tab, "refused");
  assert.equal(await tab.run(`return ${field}.value`), "Better");
  assert.equal((await edits(tab)).at(-1), "beginEdit", "it's being edited again");

  await sends("Better");
  await tell({ kind: "delivered", messages: ["q1", "q2", "q3"] });
  assert.equal(await tab.run("return document.querySelector('.tray').hidden"), true, "nothing shows until it's known");
  await settle(tab, "taken");
  assert.match(await tab.run("return document.querySelector('.tray').innerText"), /The agent already received the original message\./);
  assert.equal(await tab.run(`return ${field}.value`), "Better");
});

test("a message can be deleted while it's edited, and what was typed goes with it", async () => {
  const { tab, scene } = await host.open("queue");
  await tab.run(`${button("Edit")}.click(); ${field}.value = "Half a thought"; ${button("Delete")}.click(); ${frame}`);
  assert.equal(await tab.run(`return ${field}`), null);
  assert.deepEqual((await calls(tab)).flatMap((call) => (call.call === "removeMessage" ? [call.message] : [])), ["q1"]);
  assert.deepEqual(await edits(tab), ["beginEdit"], "it isn't put back in the queue first");
  await teller(tab, scene)({ kind: "message_removed", id: "q1" });
  await settle(tab, "done");
  assert.deepEqual(await tab.run(waiting), ["The", "It"]);
});

test("new words that went with the message leave nothing behind", async () => {
  const { tab, scene } = await host.open("queue");
  await tab.run(`${button("Edit")}.click(); ${field}.value = "Better"; ${button("Save")}.click()`);
  await teller(tab, scene)({ kind: "delivered", messages: ["q1", "q2", "q3"] });
  await settle(tab, "done");
  assert.equal(await tab.run("return document.querySelector('.tray').hidden"), true);
  assert.equal(await tab.run("return document.querySelectorAll('.tray li').length"), 0);
});

test("an edit that begins too late says so at once", async () => {
  const { tab } = await host.open("queue");
  await tab.run(`${button("Edit")}.click(); ${field}.value = "Half a thought"`);
  await settle(tab, "taken", "edit");
  assert.equal(await row(tab), "Copy and close,Close");
});

test("what you're writing stays when the thread is loaded again", async () => {
  const { tab, scene } = await host.open("queue");
  const load = (thread: string) => tab.run(`meh.hear({ tell: "load", thread: "${thread}", summary: ${JSON.stringify(scene.summary)}, events: ${JSON.stringify(scene.events)}, place: null, sending: [], picturesHere: [] }); ${frame}`);
  await tab.run(`${button("Edit")}.click(); ${field}.value = "Half a thought"`);
  await load(scene.thread);
  assert.equal(await tab.run(`return ${field}.value`), "Half a thought");
  await load("01JTHREADANOTHER0000000000");
  assert.equal(await tab.run(`return ${field}`), null);
});

test("Enter saves an edit, but starts a new line on a phone", async () => {
  for (const [platform, saves] of [["desktop", true], ["mobile", false]] as const) {
    const { tab } = await host.open("queue", { platform, width: platform === "mobile" ? 390 : 1000 });
    if (platform === "mobile") await tab.run("document.querySelector('.tray-line').click()");
    await tab.run(`${button("Edit")}.click()`);
    await tab.key("Enter");
    assert.equal((await edits(tab)).includes("editMessage"), saves, platform);
    assert.equal(await tab.run(`return ${field} === null`), saves, platform);
  }
});

test("what you were writing isn't lost when the agent takes the message first", async () => {
  const { tab, scene } = await host.open("queue");
  await tab.run(`${button("Edit")}.click(); document.activeElement.value = "Half a thought"`);
  await teller(tab, scene)({ kind: "delivered", messages: ["q1", "q2", "q3"] });
  assert.match(await tab.run("return document.querySelector('.tray').innerText"), /The agent already received the original message\./);
  await tab.run("meh.hear({ tell: 'dismiss' }); document.querySelector('.tray textarea').focus()");
  await tab.key("Escape");
  await tab.run(`${button("Copy and close")}.click()`);
  assert.deepEqual((await calls(tab)).flatMap<string | boolean>((call) => (call.call === "copy" ? [call.text] : call.call === "closable" ? [call.on] : [])), [true, false, "Half a thought"]);
  assert.equal(await tab.run("return document.querySelector('.tray').hidden"), true);
});

const rowsBehind = "[...document.querySelectorAll('.task')].filter((row) => row.checkVisibility()).map((row) => row.innerText.replace(/\\s+/g, ' ').trim())";
const behind = (tab: Tab) => tab.run<string[]>(`return ${rowsBehind}`);

test("what still runs in the background is shown under the conversation until it ends", async () => {
  const { tab, scene } = await host.open("background");
  const [before, ...more] = await behind(tab);
  assert.equal(before, "Run the whole test suite 8m");
  assert.deepEqual(more, []);
  await teller(tab, scene)({ kind: "background", tasks: [] });
  assert.deepEqual(await behind(tab), []);
});

test("what still runs and what it waits for is there before the turns they began in are", async () => {
  const newest = (scene: Scene) => void (scene.events = scene.events.slice(-1));
  const background = await host.open("background", { edit: newest });
  assert.deepEqual(await behind(background.tab), ["Run the whole test suite 8m"]);
  const waiting = await host.open("waiting", { edit: newest });
  assert.match(await waiting.tab.run("return document.querySelector('.waits').innerText"), /^Waiting for checks on #482/);
  const wakesUp = await host.open("finished", { edit: (scene) => void (scene.summary.waiting = [{ ids: [], kind: "timer", label: "Look at the deploy", text: "Look at the deploy", at_ms: NOW + 60_000, show_time: true, is_timer: true }]) });
  assert.match(await wakesUp.tab.run("return document.querySelector('.waits').innerText"), /Look at the deploy/);
});

test("several things in the background show directly in the unified live dock while the agent works", async () => {
  const { tab, scene } = await host.open("backgroundBeside");
  const [first, second, ...more] = await behind(tab);
  assert.equal(first, "Run the whole test suite 8m");
  assert.match(second!, /^Time every test.* took$/);
  assert.deepEqual(more, []);
  await teller(tab, scene)({ kind: "background", tasks: [{ id: "b1", subject: "Run the whole test suite" }] });
  assert.deepEqual(await behind(tab), ["Run the whole test suite 8m"]);
});

const prints = (minutesAgo: number | null, ...lines: string[]) => printsFrom("./dev test", minutesAgo, ...lines);
const printsFrom = (command: string | null, minutesAgo: number | null, ...lines: string[]) => {
  const last_ms = minutesAgo === null ? null : NOW - minutesAgo * 60_000;
  const printed = { line: lines.at(-1) ?? null, last_ms, silent_from_ms: last_ms && last_ms + 5 * 60_000, command, output: lines.join("\n") };
  return `meh.hear(${JSON.stringify({ tell: "printed", task: "b1", printed } satisfies Tell)});`;
};
const openTasks = `document.querySelectorAll(".task .title").forEach((title) => title.click()); ${atRest}`;
const printsOne = () => prints(0, "test 1");

test("something in the background shows its latest line, and opens to more", async () => {
  const { tab } = await host.open("background");
  const row = async () => (await behind(tab))[0]!;
  const inside = () => tab.run<string>("const it = document.querySelector('.task .output'); return it.checkVisibility() ? it.innerText : ''");
  const press = () => tab.run("document.querySelector('.task .title').click()");
  await press();
  assert.equal((await inside()).trim(), "Stop", "nobody knows yet if it prints");
  await tab.run(prints(null));
  assert.match(await inside(), /^No output yet\s+Stop\s+\.\/dev test$/);
  await press();

  assert.equal(await row(), "Run the whole test suite 8m", "a server that never prints isn't silent");
  await tab.run(prints(0, "test 1", "test 2"));
  assert.equal(await row(), "Run the whole test suite test 2 8m");
  await tab.run(prints(6, "test 2"));
  assert.equal(await row(), "Run the whole test suite No output for 6m 8m");

  await press();
  assert.equal(await row(), "Run the whole test suite 8m Last output 6 minutes ago Stop ./dev test test 2");
  await tab.run(prints(0, "test 3", "test 4"));
  assert.match(await inside(), /^Last output just now\s+Stop\s+\.\/dev test\ntest 3\ntest 4$/);
});

test("an open command wraps what it printed in line with its title, and doesn't repeat a title that is the command", async () => {
  const long = "x".repeat(400);
  for (const [platform, width] of [["desktop", 1000], ["mobile", 390]] as const) {
    const { tab } = await host.open("background", { platform, width });
    await tab.run(`${openTasks} ${prints(0, ...Array.from({ length: 19 }, (_, i) => `${i} ${long}`), "the end")} ${atRest}`);
    const seen = await tab.run<object>(`
      const [title, bar, command, tail, words] = [".title", ".bar > span", ".command", ".tail", ".tail code"].map((it) => document.querySelector(".task " + it));
      const left = (it) => Math.round(it.getBoundingClientRect().left);
      return { lined: [bar, command, words].map((it) => left(it) - left(title)), over: tail.scrollWidth - tail.clientWidth, isTall: tail.scrollHeight > tail.clientHeight, isAtEnd: Math.abs(tail.scrollTop) < 1, hasCommand: command.checkVisibility() }`);
    assert.deepEqual(seen, { lined: [0, 0, 0], over: 0, isTall: true, isAtEnd: true, hasCommand: true }, platform);
    await tab.run(`${printsFrom(null, 0, "test 1")} ${atRest}`);
    assert.equal(await tab.run("return document.querySelector('.task .command').checkVisibility()"), false, platform);
  }
});

test("a command goes silent by itself when nothing more is heard", async () => {
  const { tab } = await host.open("background");
  await tab.run(printsOne());
  await tab.run("passes(40 * 60_000)");
  assert.equal((await behind(tab))[0], "Run the whole test suite No output for 40m 48m");
});

test("a row of what still runs opens wherever you press it", async () => {
  for (const [platform, width] of [["desktop", 1000], ["mobile", 390]] as const) {
    const { tab, scene } = await host.open("needsYou", { platform, width });
    await teller(tab, scene)({ kind: "background", tasks: [{ id: "b1", subject: "Run the whole test suite" }] });
    await tab.run(`${printsOne()} ${atRest}`);
    const dead = await tab.run<string[]>(`return [...document.querySelectorAll(".going > li")].flatMap((row) => {
      const { left, right, top, height } = row.getBoundingClientRect();
      const pressed = (x) => document.elementFromPoint(x, top + height / 2).closest("button");
      const all = Array.from({ length: Math.floor(right - left) - 4 }, (_, i) => left + 2 + i);
      return all.filter((x) => row.querySelector(".title") !== pressed(x)).map((x) => row.className + " at " + Math.round(x - left));
    })`);
    assert.deepEqual(dead, [], platform);
  }
});

test("something in the background is stopped from inside its row, and only once", async () => {
  const { tab } = await host.open("background");
  const stopButton = "document.querySelector('.task .button')";
  assert.equal(await tab.run(`return ${stopButton}.checkVisibility()`), false);
  await tab.run(openTasks);
  await tab.run(`${stopButton}.click(); ${stopButton}.click()`);
  assert.deepEqual(await tab.run(`return [${stopButton}.innerText, ${stopButton}.disabled, document.querySelector(".task .output").hidden]`), ["Stopping", true, false]);
  assert.equal((await calls(tab)).filter(({ call }) => call === "stopTask").length, 1);
  const [stop] = await calls(tab);
  assert.deepEqual(stop && "task" in stop && [stop.call, stop.task], ["stopTask", "b1"]);
});

test("rows of what still runs are alike: one line, with the time and the arrow in one column", async () => {
  for (const width of [1000, 360]) {
    const { tab, scene } = await host.open("needsYou", { width });
    await now(tab, scene, "01JTHREADINSTALLMACOS00000", { state: "working", is_working: true, asks: null });
    await teller(tab, scene)({ kind: "background", tasks: [{ id: "b1", subject: "Run the whole test suite", since_ms: NOW - 9 * 60_000 }] });
    await tab.run(`${printsOne()} ${atRest}`);
    const rows = await tab.run<number[][]>(`return [...document.querySelectorAll(".going > li")].map((row) => {
      const box = (what) => row.querySelector(what).getBoundingClientRect();
      return [row.offsetHeight, box(".took, .facts").right, box(".is-opens").left].map(Math.round);
    })`);
    assert.equal(rows.length, 3);
    for (const row of rows) assert.deepEqual(row, rows[0], `at ${width}`);
  }
});

const cells = (tab: Tab, at = 0) => tab.run<string[]>(`return [...document.querySelectorAll(".task")[${at}].querySelectorAll(".in-columns li")].map((row) => row.innerText.replace(/\\s+/g, " ").trim())`);

test("an agent in the background shows its own latest steps, and keeps its height while they change", async () => {
  for (const width of [1000, 360]) {
    const { tab, scene } = await host.open("helpers", { width });
    if (width > 520) assert.deepEqual(await behind(tab), ["Garden issues #11 to #207 Running git log --grep='#142' origin/main 3m", "Garden issues #213 to #320 GitHub: list issues. It failed. 3m", "Garden issues #322 to #378 3m"]);
    await tab.run(openTasks);
    const heights = () => tab.run<number[]>("return [...document.querySelectorAll('.task')].map((row) => row.offsetHeight)");
    const before = await heights();
    assert.equal(new Set(before).size, 1, `at ${width}: ${before}`);
    const [read, ran, searched, runs, ...more] = await cells(tab);
    assert.deepEqual([read, ran, searched, more], ["Read SKILL.md", "Ran jq 'sort_by(.number)' open.json 6s", "Searched offline queue", []]);
    assert.match(runs!, /^Running git log --grep='#142' origin\/main \ds$/);
    assert.deepEqual(await cells(tab, 1), ["Used GitHub: list issues It failed. 6s"]);
    assert.deepEqual(await tab.run("return [...document.querySelectorAll('.task .bar span')].map((it) => it.innerText)"), ["Last step just now", "Last step just now", "Working"]);
    await teller(tab, scene)({ kind: "step", id: "n1", helper: "a2", action: "edit", subject: "a.rs", status: "running" });
    assert.deepEqual(await cells(tab, 2), ["Editing a.rs"]);
    const starts = await tab.run<number[]>("return [...document.querySelectorAll('.in-columns .said')].map((what) => what.offsetLeft)");
    assert.equal(new Set(starts).size, 1, `whatever they did, at ${width}: ${starts}`);
    assert.deepEqual(await heights(), before, `at ${width}`);
  }
});

test("an agent in the background goes on into your next turn, and stays open if you were watching it", async () => {
  const { tab, scene } = await host.open("helpers", { width: 1000 });
  const tell = teller(tab, scene);
  await tell({ kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } });
  await tab.run(openTasks);
  await tell({ kind: "user_message", id: "m2", device: "desk", content: [{ type: "text", text: "Label them too." }] });
  await tell({ kind: "turn_started" });
  assert.match((await cells(tab)).at(-1)!, /^Running git log/);
  await tell({ kind: "step", id: "h5", helper: "a0", action: "run", subject: "git log --grep='#142' origin/main", status: "done" });
  await tell({ kind: "step", id: "h6", helper: "a0", action: "read", subject: "a.rs", status: "running" });
  const [, , ended, next] = await cells(tab);
  assert.match(ended!, /^Ran git log/);
  assert.match(next!, /^Reading a\.rs/);
  assert.deepEqual([...tab.errors, ...(await calls(tab)).filter(({ call }) => call === "broke")], []);
});

const sendWorkflow = (progress: WorkflowProgress) => `meh.hear(${JSON.stringify({ tell: "workflow", task: "w1", progress } satisfies Tell)});`;
const workflowRows = (tab: Tab) => tab.run<string[]>(`return [...document.querySelectorAll(".workflow > li")].map((row) => row.innerText.replace(/\\s+/g, " ").trim())`);
const clickRow = (name: string) => `[...document.querySelectorAll(".workflow button")].find((button) => button.textContent === ${JSON.stringify(name)}).click();`;

test("a workflow says how far it is, and opens to its steps and agents", async () => {
  const { tab, scene } = await host.open("workflow", { width: 1000 });
  const { progress } = scene.workflow!;
  await tab.run(sendWorkflow(progress));
  assert.match((await behind(tab))[0]!, / Answer, 3 of 7 done 1h 07m$/);
  await tab.run(openTasks);
  assert.equal(await tab.run("return document.querySelector('.task .bar').innerText.replace(/\\s+/g, ' ')"), "4 agents running Stop");
  assert.ok(await tab.run("return document.querySelector('.task .bar .button').getBoundingClientRect().bottom <= document.querySelector('.workflow').getBoundingClientRect().top + 1"), "Stop is on top");
  assert.deepEqual(await workflowRows(tab), [
    "Design 4 agents 2m", "Fix 9 agents 5m", "Answer 3 of 7 done, 1 failed 39m",
    "phones Running mise lint 22m", "branch Reading worktree.rs 21m", "desktop Running mise test sidebar:: 20m", "skills Searching for is_left 19m",
    "secrets Opus 14m", "2 done", "Land Not started",
  ]);

  await tab.run(clickRow("phones"));
  assert.ok((await workflowRows(tab)).includes("Act on the review of your fixes. Area: phones. Running mise lint"));
  await tab.run(clickRow("2 done"));
  assert.ok((await workflowRows(tab)).includes("gateway Opus 19m"));
  await tab.run(clickRow("Answer"));
  assert.deepEqual((await workflowRows(tab)).length, 4);
  await tab.run(sendWorkflow({ ...progress, steps: progress.steps.map((step) => ({ ...step, done: step.total, running: 0, is_over: step.total > 0, agents: [] })) }));
  assert.deepEqual((await workflowRows(tab)).length, 4, "what you closed stays closed when it's over");
  assert.deepEqual([...tab.errors, ...(await calls(tab)).filter(({ call }) => call === "broke")], []);
});

test("a large workflow lists a few agents and counts the rest, and keeps its height and your place", async () => {
  const { tab, scene } = await host.open("workflow", { width: 1000 });
  const large = workflowAt(NOW, 28);
  await tab.run(sendWorkflow(large));
  await tab.run(openTasks);
  const rows = await workflowRows(tab);
  assert.ok(rows.includes("24 more running"), rows.join("\n"));
  const height = () => tab.run<number>("return document.querySelector('.task').offsetHeight");
  await tab.run(`${clickRow("24 more running")} [...document.querySelectorAll(".workflow button")].find((button) => button.textContent === "24 more running").focus();`);
  assert.equal((await workflowRows(tab)).length, rows.length + 24);
  const before = await height();
  await tab.run(sendWorkflow(scene.workflow!.progress));
  assert.equal(await height(), before);
  await tab.run(sendWorkflow(large));
  assert.equal(await height(), before);
});

test("a workflow keeps your place by keyboard when the agent you were at ends, and marks what failed or was skipped", async () => {
  const { tab, scene } = await host.open("workflow", { width: 1000 });
  const { progress } = scene.workflow!;
  await tab.run(sendWorkflow(progress));
  await tab.run(openTasks);
  await tab.run(`[...document.querySelectorAll(".workflow button")].find((button) => button.textContent === "phones").focus()`);
  const [design, fix, answer, land] = progress.steps as [WorkflowStep, WorkflowStep, WorkflowStep, WorkflowStep];
  const agents = answer.agents.map((agent) => (agent.name === "phones" ? { ...agent, status: "done" as const, ended_ms: NOW } : agent));
  await tab.run(sendWorkflow({ ...progress, steps: [{ ...design, failed: design.total }, { ...fix, total: 0, done: 0, agents: [] }, { ...answer, done: 4, running: 3, agents }, land] }));
  assert.equal(await tab.run("return document.activeElement.textContent"), "Answer");
  assert.deepEqual((await workflowRows(tab)).slice(0, 2), ["Design 4 agents, 4 failed 2m", "Fix Skipped"]);
  assert.ok(await tab.run("return !!document.querySelector('.workflow > li .is-failed')"));
});

test("a workflow fits a phone, with how far it is and rows you can press", async () => {
  const { tab, scene } = await host.open("workflow", { width: 360, platform: "mobile" });
  await tab.run(sendWorkflow(scene.workflow!.progress));
  assert.match((await behind(tab))[0]!, / 3 of 7 done 1h 07m$/);
  await tab.run(openTasks);
  const sizes = await tab.run<{ low: number; over: number }>(`
    const rows = [...document.querySelectorAll(".workflow > li:has(button)")].map((row) => row.getBoundingClientRect());
    const task = document.querySelector(".task").getBoundingClientRect();
    return { low: Math.min(...rows.map((row) => row.height)), over: Math.max(...rows.map((row) => row.right)) - task.right }`);
  assert.ok(sizes.low >= 44 && sizes.over <= 0, JSON.stringify(sizes));
});

test("a long command in the background ends in an ellipsis, clear of its time", async () => {
  for (const width of [1000, 360]) {
    const { tab } = await host.open("backgroundLong", { width });
    await tab.run(prints(null));
    const line = await tab.run<{ isCut: boolean; display: string; overflow: string; gap: number; over: number }>(`
      const row = document.querySelector(".task");
      const said = row.querySelector(".title"), time = row.querySelector(".took"), arrow = row.querySelector(".is-opens");
      const { display, textOverflow } = getComputedStyle(said);
      const right = (node) => node.getBoundingClientRect().right;
      return { isCut: said.scrollWidth > said.clientWidth, display, overflow: textOverflow,
        gap: time.getBoundingClientRect().left - right(said), over: right(arrow) - right(row) };`);
    assert.deepEqual([line.isCut, line.display, line.overflow], [true, "block", "ellipsis"], `at ${width}`);
    assert.ok(line.gap >= 6 && line.over <= 0, `at ${width}: ${JSON.stringify(line)}`);
  }
});

test("a card follows what's known about the thing, and opens it", async () => {
  const { tab, scene } = await host.open("finished");
  const cards = () => tab.run<string[]>("return [...document.querySelectorAll('.thing')].map((card) => card.innerText.replace(/\\s+/g, ' '))");
  const hear = (made: Made[], thread = scene.thread) => tab.run(`meh.hear({ tell: "made", thread: ${JSON.stringify(thread)}, made: ${JSON.stringify(made)} }); ${frame}`);
  const card = scene.made![0]!;
  assert.deepEqual(await cards(), ["fix(auth): Refresh each token once acme/api-server#482 +182 −40 4 files"]);
  await hear([{ ...card, title: "<b>Bold</b>", icon: "git-merge", tone: "merged", facts: card.facts.slice(0, 1) }]);
  assert.deepEqual(await cards(), ["<b>Bold</b> acme/api-server#482"]);
  await tab.run("document.querySelector('.thing').click()");
  assert.deepEqual((await calls(tab)).map((call) => call.call === "openLink" && call.url), [card.link]);
  await hear([], "another");
  assert.equal((await cards()).length, 1);
  await hear([]);
  assert.match(await tab.run("return document.querySelector('.made').innerText"), /#482, draft/);
});

test("a card is two lines at any width", async () => {
  for (const width of [320, 480, 481, 1000]) {
    const { tab, scene } = await host.open("finished", { width });
    const card = scene.made![0]!;
    const long: Made = { ...card, title: "Long ".repeat(40), facts: [card.facts[0]!, { is: "lines", added: 104_233, removed: 98_120 }, { is: "words", spare: "1200 files", words: "" }] };
    await tab.run(`meh.hear({ tell: "made", thread: ${JSON.stringify(scene.thread)}, made: ${JSON.stringify([long])} }); ${frame}`);
    const found = await tab.run<{ overflows: boolean; fits: boolean; height: number }>(`
      const card = document.querySelector(".thing"), right = (node) => node.getBoundingClientRect().right;
      const facts = [...card.querySelectorAll(".facts > *")].filter((one) => one.checkVisibility());
      const fits = Math.max(...facts.map(right)) <= right(card);
      return { overflows: card.scrollWidth > card.clientWidth, fits, height: card.offsetHeight };`);
    assert.deepEqual([found.overflows, found.fits, found.height], [false, true, 54], String(width));
  }
});

test("what it waits for can be cancelled", async () => {
  const { tab, scene } = await host.open("waiting");
  assert.match(await tab.run("return document.querySelector('.waits').innerText"), /^Waiting for checks on #482\.\s+Cancel$/);
  await tab.run(`${button("Cancel")}.click()`);
  assert.deepEqual((await calls(tab)).map((call) => call.call === "cancelWait" && call.wait), ["w1"]);
  await teller(tab, scene)({ kind: "wait_over", id: "w1", end: "cancelled", note: "Stopped waiting for checks on #482." });
  assert.equal(await tab.run("return document.querySelector('.waits').hidden"), true);
  assert.match(await tab.run("return document.querySelector('.log').innerText"), /Stopped waiting for checks/);
});

test("a thread says it's starting until its turn does, in the place where it then says what it does", async () => {
  const { tab, scene } = await host.open("starting");
  const line = "document.querySelector('.starting')";
  const isShown = () => tab.run<boolean>(`return !${line}.hidden`);
  const left = (of: string) => tab.run<number>(`return document.querySelector("${of}").getBoundingClientRect().left`);
  assert.equal(await tab.run(`return ${line}.innerText.trim()`), "Starting.");
  assert.equal(await isShown(), true);
  const was = await left(".starting");
  await tab.run(`meh.hear({ tell: "held", thread: ${JSON.stringify(scene.thread)}, held: { by: "away", device: "linux-02" } }); ${frame}`);
  assert.equal(await isShown(), false, "what holds it up says more");
  await tab.run(`meh.hear({ tell: "held", thread: ${JSON.stringify(scene.thread)}, held: null }); ${frame}`);
  assert.equal(await isShown(), true);
  await teller(tab, scene)({ kind: "turn_started" });
  assert.equal(await isShown(), false);
  assert.equal(await tab.run("return document.querySelector('.turn:last-child .fold-status').innerText.trim()"), "Thinking");
  assert.equal(await left(".turn:last-child .fold"), was);
});

test("a thread whose device is offline says so, until its turn starts", async () => {
  const { tab, scene } = await host.open("held");
  const line = "document.querySelector('.held')";
  const hold = (held: object | null, thread = scene.thread) => tab.run(`meh.hear({ tell: "held", thread: ${JSON.stringify(thread)}, held: ${JSON.stringify(held)} }); ${frame}`);
  const shown = () => tab.run<{ isShown: boolean; said: string }>(`
    return { isShown: !${line}.hidden, said: ${line}.innerText.replace(/\\s+/g, " ") };`);
  assert.deepEqual(await shown(), { isShown: true, said: "linux-02 is offline Starts when the device is back online." });
  await hold(null, "another");
  assert.equal((await shown()).isShown, false, "that's about another thread");
  await hold({ by: "away", device: "linux-02" });
  await teller(tab, scene)({ kind: "turn_started" });
  assert.equal((await shown()).isShown, false);
  assert.doesNotMatch(await tab.run("return document.querySelector('.log').innerText"), /offline/i, "nothing of it stays");
});

test("a thread in line says how many start before it, and leads to the limit", async () => {
  const { tab, scene } = await host.open("limited");
  const line = "document.querySelector('.held')";
  const said = () => tab.run<string>(`return ${line}.innerText.replace(/\\s+/g, " ")`);
  assert.equal(await said(), "linux-02 is at its limit of 16 agents This starts after 2 other threads. Change limit");
  await tab.run(`${button("Change limit")}.click()`);
  assert.deepEqual((await calls(tab)).map((call) => call.call), ["changeLimit"]);
  await tab.run(`meh.hear({ tell: "held", thread: ${JSON.stringify(scene.thread)}, held: ${JSON.stringify({ ...scene.held!, most: 1, ahead: 0 })} }); ${frame}`);
  assert.equal(await said(), "linux-02 is at its limit of 1 agent This starts next. Change limit");
  await teller(tab, scene)({ kind: "turn_started" });
  assert.equal(await tab.run(`return ${line}.hidden`), true);
});

test("a thread whose agent was removed says so, and adds it back unless that is only on its device", async () => {
  const { tab, scene } = await host.open("agentOff");
  const said = () => tab.run<string>(`return document.querySelector(".held").innerText.replace(/\\s+/g, " ").trim()`);
  assert.equal(await said(), "Antigravity was removed Add back");
  const canResume = () => tab.run<boolean>(`return document.querySelector(".resume").checkVisibility()`);
  assert.equal(await canResume(), false, "it can't go on yet");
  await tab.run(`${button("Add back")}.click()`);
  assert.deepEqual((await calls(tab)).map((call) => call.call), ["turnOn"]);
  const there = { by: "agent_off", words: "Antigravity is off on atlas", undone_with: null };
  await tab.run(`meh.hear({ tell: "held", thread: ${JSON.stringify(scene.thread)}, held: ${JSON.stringify(there)} }); ${frame}`);
  assert.equal(await said(), "Antigravity is off on atlas");
  await tab.run(`meh.hear({ tell: "held", thread: ${JSON.stringify(scene.thread)}, held: null }); ${frame}`);
  assert.equal(await canResume(), true);
});

test("a page the agent shows says where it is, and opens beside the conversation", async () => {
  const { tab } = await host.open("pages");
  const cards = await tab.run<string[]>("return [...document.querySelectorAll('.card-button')].map((card) => card.innerText.replace(/\\s+/g, ' ').trim())");
  assert.deepEqual(cards, ["Docs localhost:5173/docs", "localhost:5174 Link"]);
  await tab.run("for (const card of document.querySelectorAll('.card-button')) card.click()");
  const opened = (await calls(tab)).map((call) => call.call === "openPanel" && [call.name, call.detail]);
  assert.deepEqual(opened, [["page", "http://localhost:5173/docs/"], ["page", "http://localhost:5174/"]]);
});

test("a page or phone an agent used has a card while it's live, and is with its work once it's closed", async () => {
  const { tab, scene } = await host.open("screens");
  const seen = (what: string) => tab.run<string[]>(`return [...document.querySelectorAll(${JSON.stringify(what)})].filter((one) => one.checkVisibility()).map((one) => one.innerText.replace(/\\s+/g, " ").trim())`);
  assert.deepEqual(await seen(".screen"), ["iPhone 18 Pro Live · iOS 27.3", "To-dos Live · localhost:3000"]);
  assert.deepEqual(await seen(".used"), []);
  await tab.run("document.querySelector('.screen').click()");
  assert.deepEqual((await calls(tab)).map((call) => call.call === "openScreen" && call.screen), [{ by: "meh:ios-simulator", id: "phone" }]);
  await tab.run(`meh.hear({ tell: "screens", thread: ${JSON.stringify(scene.thread)}, open: [] }); ${frame}`);
  assert.deepEqual(await seen(".screen, .used"), []);
  await tab.run(`document.querySelector(".fold .act").click(); ${atRest}`);
  assert.deepEqual(await seen(".used"), ["Used iPhone 18 Pro · iOS 27.3", "Used Swipe actions, explained · example.com/a/rather/long/address/that/does/not/fit", "Used To-dos · localhost:3000"]);
  assert.equal((await seen(".tile")).length, 5);
  await tab.run(`[...document.querySelectorAll(".used")].at(-1).parentElement.querySelector(".tile").click(); ${atRest}`);
  assert.equal(await tab.run("return document.querySelector('.viewer').open"), true);
});

test("pictures the agent opened are small on the line that's closed, and below their steps once it's open", async () => {
  const { tab } = await host.open("looked");
  const folds = () => tab.run<number[]>(`${atRest} return [...document.querySelectorAll(".fold")].map((fold) => fold.querySelectorAll(".tile").length)`);
  assert.deepEqual(await folds(), [3, 1]);
  await tab.run(`document.querySelectorAll(".fold .tile")[1].click(); ${atRest}`);
  assert.deepEqual(await tab.run(`return [document.querySelector(".viewer").open, document.querySelector(".viewer-strip [aria-current=true]").getAttribute("aria-label"), document.querySelector(".fold .act").getAttribute("aria-expanded")]`), [true, "settings-2.png", "false"]);
  await tab.run(`document.querySelector(".viewer").close(); document.querySelectorAll(".fold .act").forEach((b) => b.click()); ${atRest}`);
  assert.deepEqual(await folds(), [0, 0]);
  const rows = await tab.run<[string, number, number][]>(`return [...document.querySelectorAll(".steps > .gallery")].map((row) => [row.previousElementSibling.textContent.trim(), row.querySelectorAll(".tile").length, row.querySelector(".tile").offsetHeight])`);
  assert.deepEqual(rows, [["Read running-1000.png", 3, 48], ["Read long-1000.png", 1, 48]]);
});

test("the closed line has the newest pictures as soon as the agent opens them, and how many more there are", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  const line = () => tab.run<[string[], string]>(`return [[...document.querySelectorAll(".fold .tile")].map((tile) => tile.getAttribute("aria-label") ?? tile.title), document.querySelector(".glimpses").textContent]`);
  const height = () => tab.run<number>("return document.querySelector('.fold').offsetHeight");
  const before = await height();
  assert.deepEqual(await line(), [[], ""]);
  for (let i = 0; i < 4; i++) await tell({ kind: "step", id: `look${i}`, action: "read", subject: `${i}.png`, status: "done", result: [shot(i)] });
  await tab.run("window.third = document.querySelectorAll('.fold .tile')[2]");
  for (let i = 4; i < 6; i++) await tell({ kind: "step", id: `look${i}`, action: "read", subject: `${i}.png`, status: "done", result: [shot(i)] });
  assert.deepEqual(await line(), [[3, 4, 5, 6].map((n) => `View settings-${n}.png`), "+2"]);
  assert.equal(await height(), before);
  assert.deepEqual(await tab.run("return [...document.querySelectorAll('.fold .tile')].map((tile) => tile.offsetWidth)"), [33, 33, 33, 33]);
  assert.equal(await tab.run("return third === document.querySelector('.fold .tile')"), true, "the ones that stay aren't drawn again");
  await tell(said("m9", "The limiter is in."));
  await tell(finished);
  assert.equal((await line())[1], "+2");
  for (const platform of ["desktop", "mobile"] as const) {
    const { tab: narrow, scene: its } = await host.open("running", { platform, width: 320 });
    const tellIt = teller(narrow, its);
    for (let i = 0; i < 7; i++) await tellIt({ kind: "step", id: `look${i}`, action: "read", subject: `${i}.png`, status: "done", result: [shot(i)] });
    await tellIt(said("m9", "The limiter is in."));
    await tellIt(finished);
    const off = await narrow.run<number[]>(`${atRest} const all = document.querySelector(".glimpses"), box = all.getBoundingClientRect();
      return [...all.children].map((one) => one.getBoundingClientRect()).filter((one) => one.width < 12 || one.right > box.right + 0.5 || one.top > box.top + 8).map((one) => one.right - box.right)`);
    assert.deepEqual(off, [], platform);
  }
});

test("pictures take their place before they arrive, and a click looks at them", async () => {
  const { tab } = await host.open("gallery", { height: 1700 });
  const heights = () => tab.run<number[]>("return [...document.querySelectorAll('.tile')].map((tile) => Math.round(tile.getBoundingClientRect().height))");
  const before = await heights();
  await tab.until("return [...document.querySelectorAll('.tile')].every((tile) => tile.querySelector('img')?.naturalWidth)");
  await tab.run(atRest);
  assert.deepEqual(await heights(), before);
  assert.ok(before.every((height) => height > 40 && height <= 120), `${before}`);
  assert.equal(await tab.run("return document.querySelector('.more-pictures').textContent"), "+4");

  await tab.run("window.tile = [...document.querySelectorAll('.tile')].at(-1); tile.focus(); tile.click()");
  const about = () => tab.run<string>("return `${document.querySelector('.viewer-name').innerText}, ${[...document.querySelectorAll('.viewer-strip button')].findIndex((one) => one.ariaCurrent === 'true') + 1} of ${document.querySelectorAll('.viewer-strip button').length}`");
  assert.equal(await about(), "settings-4.png, 4 of 8");
  await tab.key("ArrowRight");
  assert.equal(await about(), "settings-5.png, 5 of 8");
  await tab.run("for (const label of ['Copy', 'Save']) document.querySelector(`.viewer [aria-label=${label}]`).click()");
  const asked = (await calls(tab)).filter((call) => call.call === "copyBlock" || call.call === "saveBlock");
  assert.deepEqual(asked.map((call) => [call.call, "block" in call && call.block]), [["copyBlock", { seq: 19, index: 0 }], ["saveBlock", { seq: 19, index: 0 }]]);
  await tab.key("Escape");
  assert.deepEqual(await tab.run("return [document.querySelector('.viewer').open, document.activeElement === tile]"), [false, true]);
});

const picture = ".viewer-cell:not([inert]) .pic";
const isDrawn = `return document.querySelector(${JSON.stringify(`${picture} img:not(.blur)`)})?.naturalWidth`;
const seen = (tab: Tab) =>
  tab.run<{ name: string; size: string; isZoomed: boolean; open: boolean }>(
    "return { name: document.querySelector('.viewer-name').innerText, size: document.querySelector('.viewer-size').innerText, isZoomed: document.querySelector('.viewer-stage').classList.contains('zoomed'), open: document.querySelector('.viewer').open }",
  );
const place = (tab: Tab) => tab.run<{ x: number; y: number; width: number; height: number }>(`return document.querySelector(${JSON.stringify(picture)}).getBoundingClientRect().toJSON()`);

async function looksAt(nth: number, options: { platform?: "mobile"; width?: number; height?: number } = {}) {
  const { tab } = await host.open("gallery", options);
  await tab.run(`document.querySelector(".several .tile:nth-child(${nth})").click()`);
  await tab.until(isDrawn);
  await tab.run(atRest);
  return tab;
}

test("the arrows and the small pictures go through all of them, as fast as you click", async () => {
  const tab = await looksAt(1);
  const [next, before] = ['.viewer [title="Next image"]', '.viewer [title="Previous image"]'];
  const canGo = () => tab.run(`return [${JSON.stringify(before)}, ${JSON.stringify(next)}].map((one) => !document.querySelector(one).disabled)`);
  assert.deepEqual(await canGo(), [false, true]);
  await tab.run(`for (const detail of [1, 2]) document.querySelector(${JSON.stringify(next)}).dispatchEvent(new MouseEvent("click", { detail, bubbles: true }))`);
  assert.equal((await seen(tab)).name, "settings-5.png");
  assert.deepEqual(await canGo(), [true, false]);
  assert.equal(await tab.run("return document.querySelectorAll('.viewer-cell').length"), 2);
  await tab.mouse(".viewer-strip button");
  assert.equal((await seen(tab)).name, "settings-1.png");
});

test("a picture alone has no arrows and nothing below", async () => {
  const { tab } = await host.open("gallery");
  await tab.run("document.querySelector('.one .tile').click()");
  await tab.run(atRest);
  assert.deepEqual(await tab.run("return ['.viewer-strip', '.viewer-stage > .icon-button'].map((one) => document.querySelector(one).checkVisibility())"), [false, false]);
});

const toPanel = '.viewer [aria-label="Open in split"]';
const toTab = '.viewer [aria-label="Open expanded"]';

test("a picture you look at moves its gallery to the side panel or a new tab, and the conversation is back", async () => {
  const tab = await looksAt(2);
  await tab.key("ArrowRight");
  await tab.mouse(".viewer [aria-label=Copy]");
  await tab.mouse(toPanel);
  assert.equal((await seen(tab)).open, false);
  const all = await calls(tab);
  const [looked] = all.flatMap((call) => (call.call === "copyBlock" ? [call.block] : []));
  const opened = all.flatMap((call) => (call.call === "openGallery" ? [call] : []));
  assert.equal(opened.length, 1);
  assert.equal(opened[0]!.items.length, 3);
  assert.equal(opened[0]!.inTab, undefined);
  assert.deepEqual(opened[0]!.items[opened[0]!.at], { is: "block", seq: looked!.seq, index: looked!.index });

  await tab.run("document.querySelector('.tile').click()");
  await tab.run(atRest);
  await tab.mouse(toTab);
  assert.equal((await seen(tab)).open, false);
  const inTab = (await calls(tab)).findLast((call) => call.call === "openGallery");
  assert.equal(inTab?.call === "openGallery" && inTab.inTab, true);
});

test("image file chips open the lightbox with siblings, while other files open via the panel", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  const chip = (name: string, bytes: number) => ({ type: "resource_link" as const, uri: `file:///work/${name}`, name, bytes });
  await tell({
    kind: "user_message",
    id: "m-files",
    device: null,
    from: { thread: "01JOTHER", title: "Vehicles" },
    content: [
      chip("blob-screen-0.png", 12_000),
      chip("pawn.glb", 44_000),
      chip("blob-screen-1.png", 14_000),
      { type: "text", text: "From the thread \"Vehicles\", not the person:\n\nSheets and model." },
    ],
  });
  await tab.run(atRest);
  await tab.run("document.querySelectorAll('.theirs .file')[1].click()");
  const openedFile = (await calls(tab)).flatMap((call) => (call.call === "openPanel" ? [[call.name, call.detail]] : []));
  assert.deepEqual(openedFile, [["file", "/work/pawn.glb"]]);

  await tab.run("document.querySelectorAll('.theirs .file')[2].click()");
  assert.equal(await tab.run("return document.querySelector('.viewer').open"), true);
  assert.equal(await tab.run("return document.querySelectorAll('.viewer-strip button').length"), 2);
  assert.equal(await tab.run("return document.querySelector('.viewer-name').innerText"), "blob-screen-1.png");
  await tab.run("for (const label of ['Copy', 'Save']) document.querySelector(`.viewer [aria-label=${label}]`).click()");
  await tab.mouse(toPanel);
  const all = await calls(tab);
  const fileActs = all.flatMap((call) => (call.call === "copyFile" || call.call === "saveFile" ? [[call.call, call.path]] : []));
  assert.deepEqual(fileActs, [["copyFile", "/work/blob-screen-1.png"], ["saveFile", "/work/blob-screen-1.png"]]);
  const gallery = all.find((call) => call.call === "openGallery");
  assert.deepEqual(gallery && { at: gallery.at, items: gallery.items }, {
    at: 1,
    items: [
      { is: "file", path: "/work/blob-screen-0.png", bytes: 12_000 },
      { is: "file", path: "/work/blob-screen-1.png", bytes: 14_000 },
    ],
  });
});

test("relative markdown images request their relative path, unsized image chips resolve via the panel, and mixed message images share one gallery", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  await tab.run(`
    window.__fetched = [];
    const origOpen = XMLHttpRequest.prototype.open;
    XMLHttpRequest.prototype.open = function (method, url, ...rest) {
      window.__fetched.push(String(url));
      return origOpen.call(this, method, url, ...rest);
    };
  `);
  await tab.run(`meh.hear({
    tell: "viewPictures",
    pictures: [{
      at: { seq: 0, index: 0 },
      block: { type: "resource_link", uri: "file:///assets/shot.png", name: "shot.png", mime: "image/png", bytes: 100 },
      path: "assets/shot.png",
    }],
    at: 0,
  })`);
  await tab.run(atRest);
  const fetched = await tab.run<string[]>("return window.__fetched");
  assert.ok(fetched.some((url) => url.endsWith(`/file/${scene.thread}/assets%2Fshot.png`)), `${fetched}`);
  await tab.run("document.querySelector('.viewer [aria-label=Close]').click()");

  await tell({
    kind: "user_message",
    id: "m-mixed",
    device: null,
    content: [
      shot(0),
      { type: "resource_link", uri: "file:///work/unsized.png", name: "unsized.png" },
      { type: "resource_link", uri: "file:///work/blob-screen-1.png", name: "blob-screen-1.png", bytes: 14_000 },
      { type: "text", text: "Mixed attachments." },
    ],
  });
  await tab.run(atRest);
  await tab.run("document.querySelectorAll('.turn:last-child .file')[0].click()");
  const unsized = (await calls(tab)).flatMap((call) => (call.call === "openPanel" ? [[call.name, call.detail]] : []));
  assert.deepEqual(unsized, [["file", "/work/unsized.png"]]);

  await tab.run("document.querySelector('.turn:last-child .tile').click()");
  assert.equal(await tab.run("return document.querySelector('.viewer').open"), true);
  assert.equal(await tab.run("return document.querySelectorAll('.viewer-strip button').length"), 2);
  await tab.run("document.querySelector('.viewer [aria-label=Close]').click()");

  await tab.run("document.querySelectorAll('.turn:last-child .file')[1].click()");
  assert.equal(await tab.run("return document.querySelector('.viewer').open"), true);
  assert.equal(await tab.run("return document.querySelectorAll('.viewer-strip button').length"), 2);
  assert.equal(await tab.run("return document.querySelector('.viewer-name').innerText"), "blob-screen-1.png");
});

test("a gallery in the side panel navigates siblings and responds to showAt", async () => {
  const { tab, scene } = await host.open("gallery", { isOneBlock: true, width: 440 });
  const pictures = [
    { at: { seq: 7, index: 0 }, block: shot(0) },
    { at: { seq: 7, index: 1 }, block: shot(1) },
  ];
  await tab.run(`meh.hear({ tell: "gallery", thread: ${JSON.stringify(scene.thread)}, hasExpired: false, pictures: ${JSON.stringify(pictures)}, at: 1 })`);
  await tab.until(isDrawn);
  assert.equal(await tab.run("return document.querySelector('.whole-picture .viewer-name').innerText"), "settings-2.png");
  assert.equal(await tab.run("return document.querySelectorAll('.whole-picture .viewer-strip button').length"), 2);
  await tab.run("meh.hear({ tell: 'showAt', at: 0 })");
  await tab.run(atRest);
  assert.equal(await tab.run("return document.querySelector('.whole-picture .viewer-name').innerText"), "settings-1.png");
});

test("a phone has no side panel to move a picture to", async () => {
  const tab = await looksAt(1, { platform: "mobile", width: 390, height: 760 });
  assert.equal(await tab.run(`return document.querySelector(${JSON.stringify(toPanel)}).checkVisibility()`), false);
});

test("a picture in the side panel zooms, moves, and can be copied and saved", async () => {
  const { tab, scene } = await host.open("gallery", { isOneBlock: true, width: 440 });
  await tab.run(`meh.hear({ tell: "only", thread: ${JSON.stringify(scene.thread)}, at: { seq: 7, index: 1 }, block: ${JSON.stringify(shot(1))} })`);
  await tab.until(isDrawn);
  await tab.run(atRest);
  const whole = await place(tab);
  assert.ok(whole.x >= 0 && whole.x + whole.width <= 440);
  await tab.mouse('.whole-picture [title="Zoom in"]');
  await tab.run(atRest);
  const closer = await place(tab);
  assert.ok(closer.width > whole.width * 1.4);
  await tab.mouse(picture, { x: 30, y: 0 });
  await tab.run(atRest);
  assert.ok(Math.abs((await place(tab)).x - closer.x - 30) < 1);
  await tab.mouse(picture);
  await tab.run(atRest);
  assert.deepEqual(await place(tab), whole);
  await tab.run("for (const label of ['Copy', 'Save']) document.querySelector(`.whole-picture [aria-label=${label}]`).click()");
  const asked = (await calls(tab)).flatMap((call) => (call.call === "copyBlock" || call.call === "saveBlock" ? [[call.call, call.block]] : []));
  assert.deepEqual(asked, [["copyBlock", { seq: 7, index: 1 }], ["saveBlock", { seq: 7, index: 1 }]]);
});

test("the wheel and a click zoom where you point, and dragging moves the picture without letting it go", async () => {
  const tab = await looksAt(1);
  const whole = await place(tab);
  await tab.wheel(picture, -100, { x: -100, y: -50 });
  await tab.until("return document.querySelector('.viewer-stage').classList.contains('zoomed')");
  const closer = await place(tab);
  const under = (box: typeof whole, x: number) => (x - box.x) / box.width;
  const pointed = whole.x + whole.width / 2 - 100;
  assert.ok(closer.width > whole.width * 1.1);
  assert.ok(Math.abs(under(whole, pointed) - under(closer, pointed)) < 0.01);
  await tab.key("0");
  await tab.run(atRest);

  await tab.key("+");
  await tab.key("+");
  await tab.run(atRest);
  const before = await place(tab);
  await tab.mouse(picture, { x: 40, y: 0 });
  await tab.run(atRest);
  assert.ok(Math.abs((await place(tab)).x - before.x - 40) < 1);
  assert.equal((await seen(tab)).isZoomed, true, "a drag isn't a click");
  await tab.mouse(picture, { x: 390, y: 0 });
  await tab.mouse(picture, { x: 390, y: 0 });
  await tab.run(atRest);
  assert.ok(Math.abs((await place(tab)).x) < 1, "its edge stays at the edge");

  await tab.key("0");
  await tab.run(atRest);
  assert.deepEqual(await place(tab), whole);
  await tab.mouse(picture);
  assert.equal((await seen(tab)).isZoomed, true);
  await tab.mouse(".viewer-stage");
  assert.equal((await seen(tab)).isZoomed, false);
  await tab.run(atRest);
  await tab.mouse(".viewer-name");
  assert.equal((await seen(tab)).open, true);
  await tab.run("Object.assign(document.querySelector('.viewer-cell:not([inert]) .pic').style, { width: '40px', translate: '200px' })");
  await tab.mouse(".viewer-stage");
  assert.equal((await seen(tab)).open, false, "a click beside it closes");
});

test("a finger swipes to the next picture, two zoom, and pulling down closes", async () => {
  const tab = await looksAt(1, { platform: "mobile", width: 390, height: 760 });
  const at = (x: number, y = 0) => ({ x, y });
  await tab.fingers(picture, [at(100)], [at(-100)]);
  assert.equal((await seen(tab)).name, "settings-3.png");
  await tab.run(atRest);
  await tab.fingers(picture, [at(-100)], [at(100)]);
  assert.equal((await seen(tab)).name, "settings-1.png");
  await tab.run(atRest);
  await tab.fingers(picture, [at(-100)], [at(100)]);
  await tab.run(atRest);
  assert.equal((await seen(tab)).name, "settings-1.png", "there's none before the first");
  const whole = await place(tab);
  assert.ok(whole.x >= 0 && whole.x + whole.width <= 390);

  await tab.fingers(picture, [at(-30), at(30)], [at(-90), at(90)]);
  assert.ok(Math.abs((await place(tab)).width / whole.width - 3) < 0.1);
  await tab.fingers(picture, [at(60)], [at(-60)]);
  assert.equal((await seen(tab)).name, "settings-1.png", "a finger moves what's zoomed");
  await tab.tapTwice(".viewer-stage");
  await tab.run(atRest);
  assert.deepEqual(await place(tab), whole);

  await tab.fingers(picture, [at(0, -20)], [at(0, 180)]);
  assert.equal((await seen(tab)).open, false);
});

test("what two fingers hold stays under them, also away from the middle", async () => {
  const tab = await looksAt(1, { platform: "mobile", width: 390, height: 760 });
  const whole = await place(tab);
  const around = { x: -70, y: -50 };
  const apart = (px: number) => [{ x: around.x - px, y: around.y - px }, { x: around.x + px, y: around.y + px }];
  const held = (box: typeof whole) => ({ x: (whole.x + whole.width / 2 + around.x - box.x) / box.width, y: (whole.y + whole.height / 2 + around.y - box.y) / box.height });
  await tab.fingers(picture, apart(15), apart(75));
  const closer = await place(tab);
  assert.ok(Math.abs(closer.width / whole.width - 5) < 0.1);
  assert.ok(Math.abs(held(closer).x - held(whole).x) < 0.01 && Math.abs(held(closer).y - held(whole).y) < 0.01, JSON.stringify([held(whole), held(closer)]));
});

test("what a Mac's trackpad pinches stays under the pointer", async () => {
  const tab = await looksAt(1);
  const whole = await place(tab);
  const at = { clientX: whole.x + 150, clientY: whole.y + 100 };
  await tab.run(`const on = document.querySelector(${JSON.stringify(picture)});
    const say = (type, scale) => on.dispatchEvent(Object.assign(new MouseEvent(type, { bubbles: true, cancelable: true, ...${JSON.stringify(at)} }), { scale }));
    say("gesturestart", 1);
    for (const scale of [1.2, 1.6, 2, 3]) say("gesturechange", scale);`);
  const closer = await place(tab);
  assert.ok(Math.abs(closer.width / whole.width - 3) < 0.01);
  assert.ok(Math.abs((at.clientX - closer.x) / closer.width - 150 / whole.width) < 0.01);
  assert.ok(Math.abs((at.clientY - closer.y) / closer.height - 100 / whole.height) < 0.01);
});

test("a slow double tap zooms, and only its second tap is kept from the system", async () => {
  const tab = await looksAt(1, { platform: "mobile", width: 390, height: 760 });
  await tab.run("window.kept = []; document.addEventListener('touchstart', (event) => kept.push(event.defaultPrevented))");
  for (const isZoomed of [true, false]) {
    await tab.tapTwice(picture, 320);
    assert.equal((await seen(tab)).isZoomed, isZoomed);
    await tab.run(atRest);
  }
  await tab.fingers(picture, [{ x: 100, y: 0 }], [{ x: -100, y: 0 }]);
  assert.equal((await seen(tab)).name, "settings-3.png");
  assert.deepEqual(await tab.run("return kept"), [false, true, false, true, false]);
});

test("only someone using the keyboard sees what has the focus", async () => {
  const { tab } = await host.open("gallery");
  const isOutlined = () => tab.run<boolean>("return getComputedStyle(document.activeElement).outlineStyle !== 'none'");
  const point = (at: string) => tab.run(`const on = document.querySelector(${JSON.stringify(at)}); on.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true })); on.click();`);
  await tab.key("Shift");
  for (const nth of [1, 2]) {
    await point(`.several .tile:nth-child(${nth})`);
    assert.equal(await tab.run("return document.activeElement.matches('.viewer')"), true);
    assert.equal(await isOutlined(), false);
    await point(".viewer [aria-label=Close]");
    await tab.until("return document.activeElement.matches('.tile')");
    assert.equal(await isOutlined(), false);
  }
  await tab.key("Shift");
  assert.equal(await isOutlined(), false);
  await tab.key("ArrowDown");
  assert.equal(await isOutlined(), true);
});

test("at the last picture the keyboard still has somewhere to be", async () => {
  const { tab } = await host.open("gallery");
  await tab.run("document.querySelector('.several .tile').click(); const next = document.querySelector('.viewer [aria-label=\"Next image\"]'); next.focus(); while (!next.disabled) next.click();");
  assert.equal(await tab.run("return document.activeElement.matches('.viewer')"), true);
});

test("pictures side by side are as tall as each other, and whole", async () => {
  for (const width of [1000, 390]) {
    const { tab } = await host.open("gallery", {
      width,
      height: 2400,
      edit: (scene) => {
        const pictures = scene.events.flatMap((event) => (event.kind === "shown" ? event.content : []));
        const asked = scene.events.find((event) => event.kind === "user_message") as { content: unknown[] };
        asked.content = [...asked.content, ...pictures.slice(1, 4)];
      },
    });
    await tab.until("return [...document.querySelectorAll('.tiles.several .tile')].every((tile) => tile.querySelector('img'))");
    const rows = await tab.run<{ height: number; fits: boolean; off: number }[][]>(`return [...document.querySelectorAll(".tiles.several")].map((row) => [...row.children].map((tile) => {
      const { width, height } = tile.getBoundingClientRect();
      const image = tile.querySelector("img");
      const box = (row.closest(".you .what") ?? row.closest(".gallery")).getBoundingClientRect();
      const fits = tile.getBoundingClientRect().right <= box.right + 0.5;
      return { height, fits, off: Math.abs(width / height - image.naturalWidth / image.naturalHeight) };
    }))`);
    assert.equal(rows.length, 3);
    for (const row of rows) {
      const heights = row.map(({ height }) => height);
      assert.ok(Math.max(...heights) - Math.min(...heights) < 1, `${width}: ${heights}`);
      assert.ok(row.every(({ fits }) => fits), `${width}: sticks out`);
      assert.ok(row.every(({ off }) => off < 0.03), `${width}: ${row.map(({ off }) => off)}`);
    }
  }
});

test("background commands show a terminal mark and read like the other rows, helpers keep the ring, and the unified dock sits right below", async () => {
  const { tab, scene } = await host.open("queue");
  await teller(tab, scene)({ kind: "background", tasks: [{ id: "b1", subject: "npm test" }, { id: "b2", subject: "Check routes", helper: "h1" }] });
  const apart = await tab.run<number>(`const at = (all) => [...document.querySelectorAll(all)].at(-1).getBoundingClientRect(); return at(".going").top - at(".turn:last-child .fold .act").bottom`);
  assert.ok(apart >= 10 && apart <= 18, `${apart}`);
  const kinds = await tab.run<{ isCommand: boolean; icon: string }[]>(`return [...document.querySelectorAll(".task")].map((row) => ({ isCommand: row.classList.contains("is-command"), icon: row.querySelector(".mark .icon").classList[1] }))`);
  assert.deepEqual(kinds, [{ isCommand: true, icon: "is-run" }, { isCommand: false, icon: "is-background" }]);
  const fonts = await tab.run<string[]>(`return [...document.querySelectorAll(".going .title")].map((title) => getComputedStyle(title).font)`);
  assert.equal(new Set(fonts).size, 1, fonts.join("\n"));
  const marks = await tab.run<string[]>(`return [".task:not(.is-command) .mark", ".plan .doing .mark"].map((all) => document.querySelector(all + " .icon").innerHTML)`);
  assert.equal(new Set(marks).size, 1, marks.join("\n"));
  const rows = await tab.run<number[]>(`return [...document.querySelectorAll(".plan li")].map((row) => row.getBoundingClientRect().height)`);
  assert.ok(rows.every((height) => height === 20), `${rows}`);
});

test("multiple external waits collapse by default, expand to rows, and cancel one or all", async () => {
  const { tab } = await host.open("waiting", {
    edit: ({ summary }) => (summary.waiting = [
      { ids: ["w1"], kind: "pr", label: "Checks on #482", text: "checks on #482", target: { is: "url", url: "https://github.com/acme/api/pull/482" }, at_ms: NOW + 60_000, show_time: false, is_timer: false },
      { ids: ["w2"], kind: "timer", label: "Apple to notarize", text: "Apple to notarize", at_ms: NOW + 120_000, show_time: true, is_timer: true },
      { ids: ["w3", "w4"], kind: "thread", label: "Fix release signing", text: '"Fix release signing"', target: { is: "thread", thread: "other" }, at_ms: NOW + 180_000, show_time: false, is_timer: false },
    ]),
  });
  assert.equal(await tab.run("return document.querySelector('.waits-summary .act').textContent.trim()"), "Waiting on 3 things");
  assert.equal(await tab.run("return document.querySelector('.waits-drawer')"), null);
  await tab.run(`document.querySelector('.waits-summary .act').click(); ${frame}`);
  assert.equal(await tab.run("return document.querySelectorAll('.waits-drawer .wait-row').length"), 3);
  await tab.run("document.querySelectorAll('.wait-row .wait-label.is-link')[0].click()");
  await tab.run("document.querySelectorAll('.wait-row .wait-label.is-link')[1].click()");
  await tab.run("document.querySelectorAll('.wait-row .wait-cancel')[2].click()");
  assert.deepEqual(
    (await calls(tab)).map((said) => said.call === "openLink" ? ["link", said.url] : said.call === "openPanel" ? ["thread", said.detail] : said.call === "cancelWait" ? ["cancel", said.wait] : null).filter(Boolean),
    [["link", "https://github.com/acme/api/pull/482"], ["thread", "other"], ["cancel", "w3"], ["cancel", "w4"]],
  );
  await tab.run(`${button("Cancel all")}.click()`);
  const cancelled = (await calls(tab)).filter((said) => said.call === "cancelWait").map((said) => said.wait);
  assert.deepEqual(cancelled.slice(-4), ["w1", "w2", "w3", "w4"]);
});

test("unified dock preserves open tasks, focus, five questions, offline marks, scroll room, and thread switches", async () => {
  const { tab, scene } = await host.open("crowded", { width: 360, height: 640 });
  await tab.run(`meh.hear({ tell: "inset", bottom: 100, joined: true }); ${atRest}`);
  await tab.run(`document.querySelector(".going > .rest > button").click(); ${atRest}`);
  const expanded = await tab.run<{ visibleRows: number }>(`
    const trayTop = document.querySelector(".tray").getBoundingClientRect().top;
    const rows = [...document.querySelectorAll(".going > li")].filter((row) => row.getBoundingClientRect().bottom <= trayTop + 1);
    return { visibleRows: rows.length };
  `);
  assert.ok(expanded.visibleRows >= 3, `expected rows visible above tray, got ${expanded.visibleRows}`);
  await tab.run(`document.querySelector(".going > .rest > button").click(); ${atRest}`);

  await tab.run(`document.querySelector(".going .title").focus()`);
  const tell = teller(tab, scene);
  await tell({ kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } });
  assert.equal(await tab.run("return document.activeElement?.textContent"), "Move payments to the new client");

  const fiveUrgent = Object.fromEntries(Object.entries(scene.subthreads!).slice(0, 6).map(([thread, one], i) => [thread, { ...one, state: i < 5 ? "needs_you" : "working", asks: i < 5 ? `Question ${i}?` : null }]));
  await tab.run(`meh.hear({ tell: "subthreads", thread: ${JSON.stringify(scene.thread)}, now: ${JSON.stringify(fiveUrgent)} }); ${frame}`);
  await tell({ kind: "background", tasks: [] });
  assert.deepEqual(await tab.run("return [document.querySelectorAll('.going > .subthread').length, document.querySelector('.going > .rest')?.innerText.trim()]"), [3, "3 more"]);

  const oneUrgentFourWorking = Object.fromEntries(Object.entries(scene.subthreads!).slice(0, 5).map(([thread, one], i) => [thread, { ...one, state: i === 0 ? "needs_you" : "working", asks: i === 0 ? "Question?" : null }]));
  await tab.run(`meh.hear({ tell: "subthreads", thread: ${JSON.stringify(scene.thread)}, now: ${JSON.stringify(oneUrgentFourWorking)} }); ${frame}`);
  await tell({ kind: "background", tasks: [{ id: "b1", subject: "npm test" }] });
  await tab.run(`document.querySelector(".going > .rest > button").click(); ${frame}`);
  await tab.run(`document.querySelector(".task .title").click(); ${frame}`);
  await tell({ kind: "user_message", id: "m2", device: "desk", content: [{ type: "text", text: "Go on." }] });
  await tell({ kind: "turn_started" });
  await tell({ kind: "turn_finished", outcome: "finished", usage: { input: 0, output: 0, cache_read: 0, cache_write: 0 } });
  assert.equal(await tab.run("return document.querySelector('.task .output')?.hidden"), false);
  await tab.run(`document.querySelector(".going > .rest > button").click(); ${frame}`);
  assert.equal(await tab.run("return document.querySelectorAll('.going > li').length"), 4);
  await tab.run(`meh.hear({ tell: "subthreads", thread: ${JSON.stringify(scene.thread)}, now: ${JSON.stringify(oneUrgentFourWorking)} }); ${frame}`);
  assert.equal(await tab.run("return document.querySelectorAll('.going > li').length"), 4, "Show fewer stays collapsed after updates");

  const delegated = scenes(NOW).delegated!;
  await tab.run(`meh.hear({ tell: "load", thread: ${JSON.stringify(delegated.thread)}, summary: ${JSON.stringify(delegated.summary)}, events: ${JSON.stringify(delegated.events)}, place: null, sending: [], picturesHere: [] }); meh.hear({ tell: "subthreads", thread: ${JSON.stringify(delegated.thread)}, now: ${JSON.stringify(delegated.subthreads)} }); ${frame}`);
  await now(tab, delegated, "01JTHREADPHONESIZECHECK000", { state: "later", is_working: false, is_away: true });
  assert.equal(await tab.run("return document.querySelector('.going .subthread').classList.contains('is-away')"), true);
  assert.match(await tab.run("return document.querySelector('.going .subthread').innerText"), /offline/);
});

test("a step's time is right beside it", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  await tell({ kind: "agent_message", id: "m8", content: [{ type: "text", text: "One more." }] });
  await tell({ kind: "step", id: "s8", action: "run", subject: "cargo bench", status: "running" });
  await tell({ kind: "step", id: "s8", action: "run", subject: "cargo bench", status: "done" }, undefined, 113_000);
  await tab.run(`${unfold} ${frame}`);
  const gap = await tab.run<number>(`
    const row = [...document.querySelectorAll(".steps .step-line")].find((one) => one.textContent.includes("cargo bench"));
    const words = document.createRange(); words.selectNodeContents(row.querySelector(".said"));
    return row.querySelector(".took").getBoundingClientRect().left - words.getBoundingClientRect().right`);
  assert.ok(gap > 0 && gap < 12, `${gap}`);
});

test("a single non-child thread wait opens from its name", async () => {
  const { tab } = await host.open("waiting", {
    edit: ({ summary }) => (summary.waiting = [{ ids: ["w"], kind: "thread", label: "Install on Linux", text: '"Install on Linux"', target: { is: "thread", thread: "a" }, at_ms: NOW + 60_000, show_time: false, is_timer: false }]),
  });
  assert.match(await tab.run<string>("return document.querySelector('.waits').innerText"), /^Waiting for "Install on Linux"\.\s+Cancel$/);
  await tab.run("document.querySelector('.waits .link').click()");
  assert.deepEqual((await calls(tab)).map((said) => said.call === "openPanel" && [said.name, said.detail]), [["thread", "a"]]);
});

test("what a finished thread waits for keeps its distance from what came last", async () => {
  const table: EventKind = { kind: "shown", by: "show", content: [{ type: "resource", uri: "file:///bench.csv", mime: "text/csv", data: { text: "host,p50\natlas,1.02\n" } }] };
  const task: EventKind = { kind: "background", tasks: [{ id: "b1", subject: "Run the whole test suite" }] };
  const lasts: Record<string, EventKind[]> = { step: [], card: [table], message: [said("m9", "I'll merge it then.")] };
  const gaps: Record<string, number> = {};
  for (const [last, events] of Object.entries(lasts)) {
    for (const [next, more] of [[".waits .entry", []], [".going", [task]]] as const) {
      const { tab } = await host.open("waiting", {
        edit: (scene) => {
          const end = scene.events.pop()!;
          for (const event of [...events, ...more]) scene.events.push({ ...event, seq: scene.events.length + 1, at_ms: end.at_ms } as Event);
          scene.events.push({ ...end, seq: scene.events.length + 1 });
          scene.summary = scene.events.reduce(summaryAfter, { ...scene.summary, background: [], waiting: [] });
        },
      });
      await tab.run(atRest);
      gaps[`${last} ${next}`] = await tab.run<number>(gapAbove(next));
    }
  }
  assert.deepEqual(gaps, { "step .waits .entry": 16, "step .going": 16, "card .waits .entry": 16, "card .going": 16, "message .waits .entry": 16, "message .going": 16 });
});

test("why a thread hasn't started keeps its distance from the task it was given", async () => {
  const { tab } = await host.open("task", {
    edit: (scene) => {
      scene.events = scene.events.slice(0, scene.events.findIndex(({ kind }) => kind === "user_message") + 1);
      scene.summary.seq = scene.events.at(-1)!.seq;
      scene.held = { by: "away", device: "linux-02" };
    },
  });
  await tab.run(atRest);
  assert.equal(await tab.run(gapAbove(".held")), 32);
});

test("what is above an answer copies it", async () => {
  const { tab } = await host.open("finished");
  await tab.run("window.copy = document.querySelector('.stamped .copy'); copy.click()");
  const copied = (await calls(tab)).flatMap((call) => (call.call === "copy" ? [call.text] : []));
  assert.match(copied[0]!, /^Refresh is now single-flight/);
  const looks = "return [copy.title, copy.querySelector('.icon').getAttribute('class')]";
  assert.deepEqual(await tab.run(looks), ["Copied", "icon is-done"]);
  await tab.until("return copy.title === 'Copy message'");
  assert.deepEqual(await tab.run(looks), ["Copy message", "icon is-copy"]);
});

const lines = Array.from({ length: 40 }, (_, i) => `Line ${i + 1}`).join("\n");
const asksInFortyLines = (scene: Scene) => {
  const event = scene.events.find((one) => one.kind === "user_message") as { content: { text: string }[] };
  event.content[0]!.text = lines;
};

test("no block touches the one above it, and what's in a list item is closer to it than the next item is", async () => {
  const blocks = ["Words.", "#### Title", "- a", "```\ncode\n```", "| a |\n|---|\n| 1 |", "> quoted", "<details><summary>Fold</summary>text</details>"];
  const pairs = blocks.flatMap((above) => blocks.filter((below) => above !== below).map((below) => `${above}\n\n${below}`));
  const lines = (text: string, first: string, rest: string) => text.split("\n").map((line, i) => (i ? rest : first) + line).join("\n");
  const items = pairs.map((pair) => `${lines(pair, "- ", "  ")}\n- next`);
  const text = [...pairs.map((pair) => lines(pair, "> ", "> ")), ...items].join("\n\n***\n\n");
  const { tab } = await host.open("heard", { width: 1000, height: 20000, edit: (scene) => {
    const said = scene.events.findLast((event) => event.kind === "agent_message") as { content: { text: string }[] };
    const heard = scene.events.find((event) => event.kind === "user_message" && event.id === "t1") as { content: { text: string }[] };
    said.content[0]!.text = heard.content[0]!.text = text;
  } });
  await tab.run(`document.querySelectorAll('.theirs .what > .link').forEach((more) => more.click()); ${atRest}`);
  for (const whose of [".agent", ".theirs"]) {
    const { count, wrong } = await tab.run<{ count: number; wrong: string[] }>(`
      const gap = (a, b) => Math.round(b.getBoundingClientRect().top - a.getBoundingClientRect().bottom);
      const said = (a) => a.localName + " " + a.textContent.slice(0, 12);
      const boxes = [...document.querySelectorAll('${whose} .md :is(blockquote, li)')].filter((box) => box.children.length === 2);
      const wrong = boxes.flatMap((box) => {
        const [a, b] = box.children;
        const next = box.nextElementSibling;
        const inside = gap(a, b);
        const isTight = inside < 4 || (box.localName === 'li' && next?.localName === 'li' && gap(box, next) < inside);
        return isTight ? [box.localName + ": " + said(a) + ", " + said(b) + ": " + inside] : [];
      });
      return { count: boxes.length, wrong };
    `);
    assert.ok(count >= 2 * pairs.length, `${count}`);
    assert.deepEqual(wrong, [], whose);
  }
});

const says = (text: string) => (scene: Scene) => {
  const event = scene.events.findLast((one) => one.kind === "agent_message") as { content: { text: string }[] };
  event.content[0]!.text = text;
};

test("a list's indent has room for its longest number", async () => {
  const { tab } = await host.open("finished", { edit: says("1. a\n2. b\n\nThen\n\n98. a\n99. b\n\nThen\n\n99. a\n100. b\n\nThen\n\n1998. a\n      1. b") });
  const [one, two, three, four, inside, digit] = await tab.run<number[]>(`
    const lists = [...document.querySelectorAll('.agent .md ol')];
    const probe = lists[0].appendChild(document.createElement('li'));
    probe.style.width = '1ch';
    return [...lists.map((list) => parseFloat(getComputedStyle(list).paddingLeft)), probe.getBoundingClientRect().width];
  `);
  assert.equal(one, 22);
  assert.ok(Math.abs(two! - one! - 0.7 * digit!) < 0.5 && Math.abs(three! - one! - 1.4 * digit!) < 0.5 && Math.abs(four! - one! - 2.1 * digit!) < 0.5, `${two}, ${three}, ${four} with ${digit} for a digit`);
  assert.equal(inside, 22);
});

test("headings step down cleanly, multi-line code has a wrap bar, and short inline code stays whole", async () => {
  const md = [
    "# One",
    "## Two",
    "### Three",
    "#### Four `core`",
    "**Bold `core`** with `#[serde(default)]` and `#[serde(default, skip_serializing_if = \"Option::is_none\")]`.",
    "- Outer bullet\n  - Inner bullet",
    "- [x] Done item\n  - [ ] Nested open item\n- [ ] Open item",
    "```sh\nmise test\n```",
    "```rust\nlet a = 1;\nlet very_long_line_that_overflows_the_reading_column = \"01234567890123456789012345678901234567890123456789\";\n```",
    "```diff\n-old\n+new\n```",
    "> Outer quote\n>\n> > Middle quote\n> >\n> > > Deep quote",
    "> مرحبا بالعالم",
  ].join("\n\n");
  const { tab } = await host.open("finished", { width: 1000, edit: says(md) });
  await tab.run(atRest);
  const info = await tab.run<{
    sizes: number[];
    h5Color: string;
    textColor: string;
    h5CodeWeight: string;
    strongCodeWeight: string;
    codeBg: string;
    codeFontSize: number;
    codeLineHeight: number;
    pLineHeight: number;
    doneColor: string;
    nestedOpenColor: string;
    openColor: string;
    bulletBorder: number;
    quoteBorder: number;
    quoteSizes: number[];
    shortNowrap: boolean;
    longNowrap: boolean;
    heads: number;
    headUserSelect: string;
    hasOverflowBefore: boolean;
    hasOverflowAfter: boolean;
    isWrappedAfter: boolean;
    rtlQuoteRightPad: number;
    rtlQuoteLeftPad: number;
  }>(`
    const last = [...document.querySelectorAll('.agent .md')].at(-1);
    const sizes = ['h2', 'h3', 'h4', 'h5', 'p'].map((tag) => parseFloat(getComputedStyle(last.querySelector(tag)).fontSize));
    const h5Color = getComputedStyle(last.querySelector('h5')).color;
    const textColor = getComputedStyle(last.querySelector('h2')).color;
    const h5CodeWeight = getComputedStyle(last.querySelector('h5 code')).fontWeight;
    const strongCodeWeight = getComputedStyle(last.querySelector('strong code')).fontWeight;
    const p = last.querySelector('p');
    const [shortCode, longCode] = [...p.querySelectorAll(':scope > code')];
    const codeStyle = getComputedStyle(shortCode);
    const tasks = [...last.querySelectorAll('li.task')];
    const doneColor = getComputedStyle(tasks[0]).color;
    const nestedOpenColor = getComputedStyle(tasks[1]).color;
    const openColor = getComputedStyle(tasks[2]).color;
    const bulletBorder = parseFloat(getComputedStyle(last.querySelector('ul > li:not(.task)'), '::before').borderTopWidth);
    const quotes = [...last.querySelectorAll('blockquote')];
    const quoteBorder = parseFloat(getComputedStyle(quotes[0], '::before').borderInlineStartWidth);
    const quoteSizes = [quotes[0], quotes[1], quotes[2]].map((el) => parseFloat(getComputedStyle(el).fontSize));
    const boxes = [...last.querySelectorAll('.codebox')];
    const scroll = boxes[1].querySelector('.code-scroll');
    const pre = boxes[1].querySelector('pre');
    const hasOverflowBefore = scroll.classList.contains('has-overflow');
    const headUserSelect = getComputedStyle(boxes[1].querySelector('.code-head')).userSelect;
    boxes[1].querySelector('.code-wrap').click();
    const q = getComputedStyle(quotes.at(-1));
    return {
      sizes,
      h5Color,
      textColor,
      h5CodeWeight,
      strongCodeWeight,
      codeBg: codeStyle.backgroundColor,
      codeFontSize: parseFloat(codeStyle.fontSize),
      codeLineHeight: parseFloat(codeStyle.lineHeight),
      pLineHeight: parseFloat(getComputedStyle(p).lineHeight),
      doneColor,
      nestedOpenColor,
      openColor,
      bulletBorder,
      quoteBorder,
      quoteSizes,
      shortNowrap: shortCode.classList.contains('nowrap'),
      longNowrap: longCode.classList.contains('nowrap'),
      heads: boxes.filter((b) => b.classList.contains('has-head')).length,
      headUserSelect,
      hasOverflowBefore,
      hasOverflowAfter: scroll.classList.contains('has-overflow'),
      isWrappedAfter: pre.classList.contains('is-wrapped'),
      rtlQuoteRightPad: parseFloat(q.paddingRight),
      rtlQuoteLeftPad: parseFloat(q.paddingLeft),
    };
  `);
  const [h2, h3, h4, h5, p] = info.sizes;
  assert.ok(h2! > h3! && h3! > h4! && h4! > h5! && h5! > p!, `expected h2 > h3 > h4 > h5 > p, got ${info.sizes}`);
  assert.equal(info.h5Color, info.textColor);
  assert.equal(info.h5CodeWeight, "600");
  assert.equal(info.strongCodeWeight, "600");
  assert.equal(info.codeBg, "rgba(0, 0, 0, 0)");
  assert.ok(info.codeLineHeight > info.codeFontSize && info.codeLineHeight <= info.pLineHeight, `expected inherited code line-height between ${info.codeFontSize} and ${info.pLineHeight}, got ${info.codeLineHeight}`);
  assert.notEqual(info.doneColor, info.openColor);
  assert.equal(info.nestedOpenColor, info.openColor);
  assert.ok(info.bulletBorder > 0, `expected border-based bullet for forced-colors, got ${info.bulletBorder}`);
  assert.ok(info.quoteBorder > 0, `expected border-based quote bar for forced-colors, got ${info.quoteBorder}`);
  assert.equal(info.quoteSizes[0], info.quoteSizes[2]);
  assert.equal(info.shortNowrap, true);
  assert.equal(info.longNowrap, false);
  assert.equal(info.heads, 2);
  assert.equal(info.headUserSelect, "none");
  assert.equal(info.hasOverflowBefore, true);
  assert.equal(info.hasOverflowAfter, false);
  assert.equal(info.isWrappedAfter, true);
  assert.equal(info.rtlQuoteRightPad, 14);
  assert.equal(info.rtlQuoteLeftPad, 0);
});

test("refined backticks, syntax highlighting, fence filenames, tall code folds, wide table copy, and bare file links work", async () => {
  const tallLines = Array.from({ length: 42 }, (_, i) => `let line_${i + 1} = ${i + 1}; // item`).join("\n");
  const md = [
    "### Heading with `core`",
    "See [**bold link**](https://example.com/docs) and `crates/meh-client/src/link.rs:697-714` plus `seen` and `Option<u64>`.",
    "```rust crates/mehd/src/prices.rs\n" + tallLines + "\n```",
    "| `cache_read` field | **Longer header<br>two lines** | Endpoint | Status | Notes |\n|---|---|---|---|---|\n| `input_cache_read` | $0.30 | `/api/v1/models/pricing/catalog` | Live | Active across all workspace providers and gateways |",
  ].join("\n\n");
  const { tab } = await host.open("finished", { width: 520, edit: says(md) });
  await tab.run(atRest);
  const info = await tab.run<{
    bodyTick: string;
    headingTick: string;
    linkTick: string;
    theadTick: string;
    preTick: string;
    boldLinkColor: string;
    linkColor: string;
    theadCodeColor: string;
    theadStrongColor: string;
    theadColor: string;
    theadAlign: string;
    lastThPadRight: number;
    bareLinkHref: string | null;
    nonPathIsLink: boolean;
    fileLabel: string | null;
    tokenCount: number;
    foldedBefore: boolean;
    foldLabelBefore: string | null;
    foldedAfter: boolean;
    foldLabelAfter: string | null;
    tableOverflow: boolean;
  }>(`
    const last = [...document.querySelectorAll('.agent .md')].at(-1);
    const p = last.querySelector('p');
    const [boldLink, fileLink] = [...p.querySelectorAll('a.link')];
    const [seenCode, nonPathCode] = [...p.querySelectorAll(':scope > code')];
    const h4Code = last.querySelector('h4 code');
    const theadThs = [...last.querySelectorAll('thead th')];
    const theadCode = last.querySelector('thead th code');
    const theadStrong = last.querySelector('thead th strong');
    const preCode = last.querySelector('pre code');
    const scroll = last.querySelector('.code-scroll');
    const foldBtn = last.querySelector('.card-fold');
    const foldedBefore = scroll.classList.contains('is-folded');
    const foldLabelBefore = foldBtn.textContent;
    foldBtn.click();
    const foldedAfter = scroll.classList.contains('is-folded');
    const foldLabelAfter = foldBtn.textContent;
    const tableScroll = last.querySelector('.table-scroll');
    last.querySelector('.tablebox > .copy').click();
    return {
      bodyTick: getComputedStyle(seenCode, '::before').content,
      headingTick: getComputedStyle(h4Code, '::before').content,
      linkTick: getComputedStyle(fileLink.querySelector('code'), '::before').content,
      theadTick: getComputedStyle(theadCode, '::before').content,
      preTick: getComputedStyle(preCode, '::before').content,
      boldLinkColor: getComputedStyle(boldLink.querySelector('strong')).color,
      linkColor: getComputedStyle(boldLink).color,
      theadCodeColor: getComputedStyle(theadCode).color,
      theadStrongColor: getComputedStyle(theadStrong).color,
      theadColor: getComputedStyle(theadThs[0]).color,
      theadAlign: getComputedStyle(theadThs[0]).verticalAlign,
      lastThPadRight: parseFloat(getComputedStyle(theadThs.at(-1)).paddingRight),
      bareLinkHref: fileLink.getAttribute('title'),
      nonPathIsLink: !!nonPathCode.closest('a'),
      fileLabel: last.querySelector('.code-file')?.textContent ?? null,
      tokenCount: last.querySelectorAll('pre code .tok-kw, pre code .tok-num, pre code .tok-cmt').length,
      foldedBefore,
      foldLabelBefore,
      foldedAfter,
      foldLabelAfter,
      tableOverflow: tableScroll.classList.contains('has-overflow'),
    };
  `);
  assert.equal(info.bodyTick, '"`"');
  assert.equal(info.headingTick, "none");
  assert.equal(info.linkTick, "none");
  assert.equal(info.theadTick, "none");
  assert.equal(info.preTick, "none");
  assert.equal(info.boldLinkColor, info.linkColor);
  assert.equal(info.theadCodeColor, info.theadColor);
  assert.equal(info.theadStrongColor, info.theadColor);
  assert.equal(info.theadAlign, "bottom");
  assert.equal(info.lastThPadRight, 0);
  assert.equal(info.bareLinkHref, "crates/meh-client/src/link.rs:697-714");
  assert.equal(info.nonPathIsLink, false);
  assert.equal(info.fileLabel, "crates/mehd/src/prices.rs");
  assert.ok(info.tokenCount >= 120, `expected syntax tokens on 42 rust lines, got ${info.tokenCount}`);
  assert.equal(info.foldedBefore, true);
  assert.equal(info.foldLabelBefore, "Show all 42 lines");
  assert.equal(info.foldedAfter, false);
  assert.equal(info.foldLabelAfter, "Show less");
  assert.equal(info.tableOverflow, true);
  const copied = (await calls(tab)).find((c) => c.call === "copy");
  assert.ok(copied && "text" in copied && copied.text.includes("| `cache_read` field |"));
});

test("search expands folded code and highlights across syntax tokens, nested bold path links stay single, and tables keep selection and clean padding", async () => {
  const tallLines = Array.from({ length: 40 }, (_, i) => (i === 36 ? "let target = Foo::bar();" : `let line_${i + 1} = ${i + 1};`)).join("\n");
  const md = [
    "See [**`src/main.rs`**](https://example.com/docs).",
    "```" + "verylongunbrokenlanguagename".repeat(3) + "\nfirst\nsecond\n```",
    "```rust\n" + tallLines + "\n```",
    "| One | Two | [Go](https://example.org) |\n|---|---|---:|\n| alpha | مرحبا | omega |",
  ].join("\n\n");
  const { tab, scene } = await host.open("finished", { width: 380, edit: says(md) });
  await tab.run(atRest);
  const msg = [...scene.events].reverse().find((e) => e.kind === "agent_message")!;
  await tab.run(`meh.hear({ tell: "find", seq: ${msg.seq}, words: ["Foo::bar"] })`);
  await tab.run(atRest);
  const info = await tab.run<{
    nestedLinks: number;
    wrapInsideHead: boolean;
    foldedAfterSearch: boolean;
    foundText: string;
    arabicCellPadRight: number;
    headerLinkTopOfCopy: boolean;
    selectionKept: string;
  }>(`
    const last = [...document.querySelectorAll('.agent .md')].at(-1);
    const nestedLinks = last.querySelectorAll('a a').length;
    const head = last.querySelector('.code-head');
    const headRect = head.getBoundingClientRect();
    const copyRect = head.querySelector('.copy').getBoundingClientRect();
    const tallBox = [...last.querySelectorAll('.codebox')][1];
    const foldedAfterSearch = tallBox.querySelector('.code-scroll').classList.contains('is-folded');
    const foundText = [...(CSS.highlights?.get('found') ?? [])].map(String).join(',');
    const cells = [...last.querySelectorAll('tbody td')];
    const arabicCellPadRight = parseFloat(getComputedStyle(cells[1]).paddingRight);
    const goLink = last.querySelector('thead a.link');
    goLink.scrollIntoView({ block: 'center' });
    const goRect = goLink.getBoundingClientRect();
    const hit = document.elementFromPoint(goRect.left + goRect.width / 2, goRect.top + goRect.height / 2);
    const sel = getSelection();
    const range = document.createRange();
    range.selectNodeContents(cells[0]);
    sel.removeAllRanges();
    sel.addRange(range);
    meh.hear({ tell: "append", event: { seq: ${scene.summary.seq + 1}, at_ms: ${msg.at_ms + 1}, kind: "agent_message", id: ${JSON.stringify(msg.id)}, content: [{ type: "text", text: ${JSON.stringify(md + "\n| beta | مرحبا | delta |")} }] }, summary: ${JSON.stringify({ ...scene.summary, seq: scene.summary.seq + 1 })} });
    ${atRest}
    return {
      nestedLinks,
      wrapInsideHead: copyRect.right <= headRect.right + 1,
      foldedAfterSearch,
      foundText,
      arabicCellPadRight,
      headerLinkTopOfCopy: !!hit?.closest('a.link'),
      selectionKept: getSelection().toString(),
    };
  `);
  assert.equal(info.nestedLinks, 0);
  assert.equal(info.wrapInsideHead, true);
  assert.equal(info.foldedAfterSearch, false);
  assert.equal(info.foundText, "Foo::bar");
  assert.equal(info.arabicCellPadRight, 20);
  assert.equal(info.headerLinkTopOfCopy, true);
  assert.equal(info.selectionKept, "alpha");
});

test("showing all of long code leaves what you read in place, and showing less the button", async () => {
  const lines = Array.from({ length: 60 }, (_, i) => `let line_${i + 1} = ${i + 1};`).join("\n");
  const { tab } = await host.open("finished", { height: 700, edit: says(`\`\`\`rust\n${lines}\n\`\`\`\n\n${"More to read.\n\n".repeat(30)}`) });
  await tab.run(`${atRest} document.querySelector(".code-scroll.is-folded").scrollIntoView({ block: "center" }); ${atRest}`);
  const top = (what: string) => tab.run<number>(`return Math.round(document.querySelector(".codebox:has(> .card-fold:not([hidden])) ${what}").getBoundingClientRect().top)`);
  const press = `document.querySelector(".codebox > .card-fold:not([hidden])").click(); ${atRest}`;
  const code = await top("pre");
  await tab.run(press);
  assert.equal(await top("pre"), code);
  await tab.run(`document.querySelector(".codebox > .card-fold:not([hidden])").scrollIntoView({ block: "center" }); ${atRest}`);
  const button = await top("> .card-fold");
  await tab.run(press);
  assert.equal(await top("> .card-fold"), button);
});

test("expanding long command output keeps the last line in view and focuses the pre", async () => {
  const { tab } = await host.open("finished", {
    edit: (scene) => {
      const step = scene.events.find((e) => e.kind === "step" && e.action === "run") as Extract<import("../../src/proto.ts").Event, { kind: "step" }>;
      step.result = [{ type: "text", text: Array.from({ length: 60 }, (_, i) => `line ${i + 1}`).join("\n") }];
    },
  });
  await tab.run(`document.querySelector('.fold > button').click(); ${atRest}`);
  await tab.run(`[...document.querySelectorAll('.step-line')].find((b) => b.textContent.includes('cargo test')).click(); ${atRest}`);
  await tab.run(`document.querySelector('.output .link').click(); ${atRest}`);
  const expanded = await tab.run<{ focusedPre: boolean; atBottom: boolean }>(`
    const pre = document.querySelector('.output .codebox pre');
    return {
      focusedPre: document.activeElement === pre,
      atBottom: pre.scrollTop > 0 && pre.scrollTop + pre.clientHeight >= pre.scrollHeight - 2,
    };
  `);
  assert.equal(expanded.focusedPre, true);
  assert.equal(expanded.atBottom, true);
});

test("a streamed code block updates its language label when corrected", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  await tab.run("document.querySelector('.turn:last-child .fold .act').click()");
  await tab.run(`meh.hear({ tell: "live", live: { live: "text", message: "m9", append: "\`\`\`js\\nconst a = 1;\\nconst b = 2;\\n\`\`\`\\n\\nAfter." } }); ${atRest}`);
  assert.equal(await tab.run("return [...document.querySelectorAll('.agent .code-lang')].at(-1)?.textContent"), "js");
  await tell(said("m9", "```py\na = 1\nb = 2\n```\n\nAfter."));
  assert.equal(await tab.run("return [...document.querySelectorAll('.agent .code-lang')].at(-1)?.textContent"), "py");
});

test("Arabic goes from right to left around code, and beside English that doesn't", async () => {
  const { tab } = await host.open("finished", { width: 1000, edit: says("شغّل `cargo test` الآن.\n\nRun `it` نعم.\n\n- أولا `a`\n  ```\n  code\n  ```\n- English `b`\n\nThen `it`.\n\n- One `d`\n- نعم `c`") });
  const [column, ...found] = await tab.run<{ left: number; right: number; code: number; words: number }[]>(`
    const box = (node) => { const { left, right } = node.getBoundingClientRect(); return { left, right }; };
    const md = [...document.querySelectorAll('.agent .md')].at(-1);
    const range = document.createRange();
    return [box(md), ...[...md.querySelectorAll('p')].map((p) => {
      range.selectNodeContents(p);
      const code = p.querySelector('code').getBoundingClientRect();
      range.setEnd(p.firstChild, p.firstChild.length);
      return { ...box(p), code: code.left, words: range.getBoundingClientRect().left };
    })];
  `);
  const [arabic, english, inArabic, englishInArabic, , , inEnglish] = found;
  assert.equal(arabic!.right, column!.right);
  assert.equal(english!.left, column!.left);
  assert.ok(arabic!.code < arabic!.words && english!.code > english!.words, "code comes after the words before it");
  assert.equal(inArabic!.right, column!.right - 22);
  assert.equal(englishInArabic!.right, column!.right - 22);
  assert.equal(inEnglish!.left, column!.left + 22);
  assert.ok(inEnglish!.words < column!.left + 200, "beside its bullet");
  assert.ok(await tab.run<number>("return document.querySelector('.agent .md li .codebox').clientWidth") > 600);
});

test("a table that has to scroll leaves its columns room, and one that fits doesn't scroll", async () => {
  const wide = "| File | What it does | Who asked | When | Checked by |\n|---|---|---|---|---|\n| `crates/meh-app/src/conversation/view.rs` | Draws the page | Mia Berg | last week | nobody yet |";
  const fits = "| Name | What it does |\n|---|---|\n| view | Draws the page, and everything that is in it, from what the gateway says about the thread |";
  const chinese = "| 名称 | 说明 |\n|---|---|\n| 视图 | 根据网关提供的内容绘制整个页面以及其中的所有元素并保持不动 |";
  const { tab } = await host.open("finished", { platform: "mobile", width: 390, edit: says([wide, fits, chinese].join("\n\n")) });
  const tables = () => tab.run<{ scrolls: boolean; lines: number[] }[]>(`
    return [...document.querySelectorAll('.agent .wide')].map((box) => ({
      scrolls: box.scrollWidth > box.clientWidth,
      lines: [...box.querySelectorAll('td')].map((cell) => Math.round((cell.clientHeight - 10) / 20)),
    }));
  `);
  const [scrolling, fitting, inChinese] = await tables();
  assert.ok(scrolling!.scrolls && !fitting!.scrolls && !inChinese!.scrolls);
  const range = await tab.run<number>(`const range = document.createRange(); return Math.max(...[...document.querySelector('.agent .wide').querySelectorAll('td + td')].map((cell) => { range.selectNodeContents(cell); return range.getBoundingClientRect().height; }))`);
  assert.ok(range < 30, `${range} high: a short cell is on one line`);
  assert.ok(Math.max(...fitting!.lines) > 1);
  await tab.size(1000, 900);
  await tab.run(atRest);
  assert.deepEqual((await tables()).map(({ scrolls }) => scrolls), [false, false, false]);
});

test("a long message of yours is cut", async () => {
  const { tab } = await host.open("finished", { edit: asksInFortyLines });
  await tab.run(`document.querySelector('.scroll').scrollTop = 0; ${atRest}`);
  const height = "return document.querySelector('.you .words').getBoundingClientRect().height";
  assert.ok((await tab.run<number>(height)) < 320);
  await tab.run(`${button("Show all")}.click(); ${frame}`);
  assert.ok((await tab.run<number>(height)) > 900);
});

test("a long message of yours is cut between two lines, at every width", async () => {
  const paragraphs = Array.from({ length: 9 }, (_, i) => `${i + 1}. ${"Look at how the orders page does \`its search\` before you start. ".repeat(1 + (i % 3))}`);
  const { tab } = await host.open("finished", { edit: (scene) => {
    const event = scene.events.find((one) => one.kind === "user_message") as { content: { text: string }[] };
    event.content[0]!.text = paragraphs.join("\n\n");
  } });
  for (const width of [320, 390, 560, 760, 1000]) {
    await tab.size(width, 900);
    await tab.run(`document.querySelector('.scroll').scrollTop = 0; ${atRest}`);
    const { shown, halfIn } = await tab.run<{ shown: number; halfIn: string[] }>(`
      const { top, bottom } = document.querySelector('.you .words').getBoundingClientRect();
      const range = document.createRange();
      const halfIn = [...document.querySelectorAll('.you .words p')].flatMap((p) => {
        range.selectNodeContents(p);
        return [...range.getClientRects()].filter((line) => line.top < bottom - 1 && line.bottom > bottom + 1).map(() => p.textContent.slice(0, 20));
      });
      return { shown: bottom - top, halfIn };
    `);
    assert.deepEqual(halfIn, [], `${width} wide`);
    assert.ok(shown > 240 && shown <= 289, `${shown} at ${width} wide`);
  }
});

test("your bubble is as wide as its longest line, whichever way it goes, or as a table in it", async () => {
  const empty = async (text: string) => {
    const { tab } = await host.open("finished", { width: 900, edit: ({ events }) => {
      const event = events.find((one) => one.kind === "user_message") as { content: { text: string }[] };
      event.content[0]!.text = text;
    } });
    return tab.run<number>(`
      const range = document.createRange();
      range.selectNodeContents(document.querySelector('.you .words p'));
      const parts = [...range.getClientRects()];
      return document.querySelector('.you .words').clientWidth - Math.max(...parts.map(({ right }) => right)) + Math.min(...parts.map(({ left }) => left));
    `);
  };
  const [english, hebrew] = [await empty("Please run the checks again and tell me what they say. ".repeat(2)), await empty("נא להריץ שוב את הבדיקות ולספר לי מה הן אומרות עכשיו ".repeat(2))];
  assert.ok(Math.abs(english) < 2 && Math.abs(hebrew) < 2, `${english} and ${hebrew} left over`);

  const { tab } = await host.open("everything", { platform: "mobile", width: 390, edit: ({ events }) => {
    const asked = events.find((one) => one.kind === "asked") as { question: string };
    asked.question = "Which one?\n\n| Name | Took |\n|---|---|\n| the first of them | 12 s |";
    const answered = events.find((one) => one.kind === "answered") as { answer: string };
    answered.answer = "Yes";
  } });
  await tab.run(`[...document.querySelectorAll('.you .asked button')].forEach((more) => more.click()); ${atRest}`);
  const [box, table] = await tab.run<number[]>("const wide = document.querySelector('.you .wide'); return [wide.clientWidth, wide.scrollWidth]");
  assert.ok(box! >= table! && box! > 120, `${table} in ${box}`);
});

test("a right-click on a message offers reply, copies all of it, and says when it came", async () => {
  const { tab } = await host.open("finished", { edit: asksInFortyLines });
  await tab.run(`document.querySelector('.scroll').scrollTop = 0; ${atRest}`);
  const isOpen = "return !document.querySelector('.menu').hidden";
  await tab.rightClick(".you .words");
  assert.match(await tab.run("return document.querySelector('.menu').innerText.replace(/\\s+/g, ' ')"), /^Reply Copy message .*\d:\d\d/);
  assert.equal((await calls(tab)).some((call) => call.call === "closable" && call.on), true);
  await tab.run("meh.hear({ tell: 'dismiss' })");
  assert.equal(await tab.run(isOpen), false);
  await tab.rightClick(".you .words");
  await tab.run(choose("Copy message"));
  assert.deepEqual((await calls(tab)).flatMap((call) => (call.call === "copy" ? [call.text] : [])), [lines]);
  await tab.until("return document.querySelector('.menu').hidden");
});

test("a right-click on selected text inside a message offers reply and copy, while multi-message selection gets the system menu", async () => {
  const { tab } = await host.open("finished");
  await tab.run("getSelection().selectAllChildren(document.querySelector('.agent .words'))");
  await tab.rightClick(".agent .words");
  assert.deepEqual(await tab.run(linesOfMenu), ["Reply", "Copy", "Copy message"]);
  await tab.run("meh.hear({ tell: 'dismiss' })");
  await tab.run("const r = document.createRange(); r.setStartBefore(document.querySelector('.you .words')); r.setEndAfter(document.querySelector('.agent .words')); const s = getSelection(); s.removeAllRanges(); s.addRange(r);");
  await tab.rightClick(".agent .words");
  assert.equal(await tab.run("return document.querySelector('.menu').hidden"), true);
});

const linkCalls = async (tab: Tab) => (await calls(tab)).filter((call) => call.call === "openLink" || call.call === "copy");
const linesOfMenu = "return [...document.querySelectorAll('.menu:not([hidden]) > button')].map((line) => line.textContent)";
const choose = (says: string) => `[...document.querySelectorAll(".menu > button")].find((line) => line.textContent === ${JSON.stringify(says)}).click()`;
const withLinks = (scene: Scene) => {
  const its = scene.events.find((event) => event.kind === "agent_message")!;
  if (its.kind === "agent_message") its.content = [{ type: "text", text: `[the docs](${site}) and [the page itself](${page}) and [a letter](${letter})` }];
};
const site = "https://x.dev/docs";
const page = "http://localhost:5173/a";
const letter = "mailto:me@x.dev";
const at = (url: string) => `a[data-url="${url}"]`;

test("a right-click on a link opens it in the browser or the panel, or copies it", async () => {
  const { tab } = await host.open("finished", { edit: withLinks });
  await tab.rightClick(at(site));
  assert.deepEqual(await tab.run(linesOfMenu), ["Open in your browser", "Copy link"]);
  await tab.run(choose("Open in your browser"));
  assert.deepEqual(await tab.run(linesOfMenu), []);
  await tab.rightClick(at(page));
  assert.deepEqual(await tab.run(linesOfMenu), ["Open in your browser", "Open in the panel", "Copy link"]);
  await tab.run(choose("Open in the panel"));
  await tab.rightClick(at(letter));
  assert.deepEqual(await tab.run(linesOfMenu), ["Copy link"]);
  await tab.run(choose("Copy link"));
  assert.deepEqual((await linkCalls(tab)).map((call) => (call.call === "copy" ? call.text : call.call === "openLink" && [call.url, !!call.outside])), [[site, true], [page, false], letter]);
});

test("a link to another thread opens it in meh, and its menu only copies it", async () => {
  const thread = "01MB6WHK4PNRQ6F5EH04ENAH6M";
  const link = `meh://thread/${thread}`;
  const { tab } = await host.open("finished", {
    edit: (scene) => {
      const its = scene.events.find((event) => event.kind === "agent_message")!;
      if (its.kind === "agent_message") its.content = [{ type: "text", text: `> Overlap: [Islands UI design overhaul](${link}) changes shell.rs` }];
    },
  });
  assert.equal(await tab.run(`return document.querySelector('${at(link)}').textContent`), "Islands UI design overhaul");
  await tab.run(`document.querySelector('${at(link)}').click()`);
  const opened = (await calls(tab)).flatMap((call) => (call.call === "openPanel" ? [[call.name, call.detail]] : []));
  assert.deepEqual(opened, [["thread", thread]]);
  await tab.rightClick(at(link));
  assert.deepEqual(await tab.run(linesOfMenu), ["Copy link"]);
  await tab.run(choose("Copy link"));
  assert.deepEqual((await linkCalls(tab)).map((call) => call.call === "copy" && call.text), [link]);
});

test("a thread's bare address reads as its title, as soon as that's known, and a link with words keeps them", async () => {
  const thread = "01MB6WHK4PNRQ6F5EH04ENAH6M";
  const link = `meh://thread/${thread}`;
  const { tab } = await host.open("finished", {
    edit: (scene) => {
      const its = scene.events.find((event) => event.kind === "agent_message")!;
      if (its.kind === "agent_message") its.content = [{ type: "text", text: `See ${link}, or [this one](${link}).` }];
    },
  });
  const said = `return [...document.querySelectorAll('${at(link)}')].map((its) => its.textContent)`;
  assert.deepEqual(await tab.run(said), [link, "this one"]);
  for (const title of ["Islands UI", "<b>Islands</b> UI overhaul"]) {
    await tab.run(`meh.hear(${JSON.stringify({ tell: "names", names: { devices: {}, profiles: {}, models: {}, threads: { [thread]: title } } })})`);
    assert.deepEqual(await tab.run(said), [title, "this one"]);
  }
});

test("a menu on a link closes when its thread turns out to be on another device", async () => {
  const { tab } = await host.open("finished", { edit: withLinks });
  await tab.rightClick(at(page));
  await tab.run(`meh.hear({ tell: "computer", name: "atlas", isOffline: false })`);
  assert.deepEqual(await tab.run(linesOfMenu), []);
});

test("a page an agent shows has the menu of a link, and Ctrl opens it in your browser", async () => {
  const { tab } = await host.open("pages");
  const docs = "http://localhost:5173/docs/";
  const card = `.card-button[data-url="${docs}"]`;
  await tab.rightClick(card);
  assert.deepEqual(await tab.run(linesOfMenu), ["Open in your browser", "Open in the panel", "Copy link"]);
  await tab.run(`document.querySelector(${JSON.stringify(card)}).dispatchEvent(new MouseEvent("click", { bubbles: true, ctrlKey: true }))`);
  await tab.run(`document.querySelector(${JSON.stringify(card)}).click()`);
  const opened = (await calls(tab)).flatMap((call) => (call.call === "openLink" ? [[call.url, !!call.outside]] : call.call === "openPanel" ? [[call.name, call.detail]] : []));
  assert.deepEqual(opened, [[docs, true], ["page", docs]]);
});

test("the menu key leaves what you selected in a link alone", async () => {
  const { tab } = await host.open("finished", { edit: withLinks });
  const menuKey = `const link = document.querySelector(${JSON.stringify(at(page))}); link.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, key: "ContextMenu" })); link.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));`;
  await tab.run(`getSelection().selectAllChildren(document.querySelector(${JSON.stringify(at(page))})); ${menuKey}`);
  assert.deepEqual(await tab.run(linesOfMenu), []);
  assert.equal(await tab.run("return getSelection().toString()"), "the page itself");
  await tab.run(`getSelection().removeAllRanges(); ${menuKey}`);
  assert.deepEqual(await tab.run(linesOfMenu), ["Open in your browser", "Open in the panel", "Copy link"]);
});

test("the menu works by keyboard", async () => {
  const { tab } = await host.open("finished", { edit: withLinks });
  const isLeftToTheSystem = (init: string) => tab.run(`return document.querySelector(${JSON.stringify(at(page))}).dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ${init} }))`);
  assert.deepEqual([await isLeftToTheSystem('key: "F10", shiftKey: true'), await isLeftToTheSystem('key: "ContextMenu"')], [true, true]);
  await tab.rightClick(at(page));
  const focused = "return document.activeElement.textContent";
  assert.equal(await tab.run(focused), "Open in your browser");
  await tab.key("ArrowDown");
  assert.equal(await tab.run(focused), "Open in the panel");
  await tab.key("ArrowDown");
  await tab.key("ArrowDown");
  assert.equal(await tab.run(focused), "Open in your browser");
  await tab.key("ArrowUp");
  assert.equal(await tab.run(focused), "Copy link");
});

test("a page on another device isn't offered in your browser", async () => {
  const { tab } = await host.open("finished", { edit: withLinks });
  await tab.run(`meh.hear({ tell: "computer", name: "atlas", isOffline: false })`);
  await tab.rightClick(at(page));
  assert.deepEqual(await tab.run(linesOfMenu), ["Open in the panel", "Copy link"]);
  await tab.rightClick(at(site));
  assert.deepEqual(await tab.run(linesOfMenu), ["Open in your browser", "Copy link"]);
});

test("Ctrl or Cmd opens a link in your browser, if it can load there", async () => {
  const { tab } = await host.open("finished", { edit: withLinks });
  const click = (held: string) => tab.run(`document.querySelector(${JSON.stringify(at(page))}).dispatchEvent(new MouseEvent("click", { bubbles: true, ${held} }))`);
  await click("");
  await click("ctrlKey: true");
  await click("metaKey: true");
  await tab.run(`meh.hear({ tell: "computer", name: "atlas", isOffline: false })`);
  await click("ctrlKey: true");
  assert.deepEqual((await linkCalls(tab)).map((call) => call.call === "openLink" && !!call.outside), [false, true, true, false]);
});

test("a right-click beside the messages opens no menu, also not the browser's", async () => {
  const { tab } = await host.open("finished");
  await tab.run("addEventListener('contextmenu', (event) => { window.isStopped = event.defaultPrevented; })");
  await tab.rightClick(".scroll");
  assert.equal(await tab.run("return window.isStopped"), true);
  assert.equal(await tab.run("return document.querySelector('.menu').hidden"), true);
});

test("the phone's menu copies the message you hold, or the answer when it's something else", async () => {
  const { tab } = await host.open("finished", { platform: "mobile", width: 390 });
  assert.equal(await tab.run("return [...document.querySelectorAll('.stamp')].some((stamp) => stamp.checkVisibility())"), false);
  for (const held of [".you p", ".stamped + .agent p", ".made"]) {
    await tab.run(`getSelection().selectAllChildren(document.querySelector(${JSON.stringify(held)})); meh.hear({ tell: "copyMessage" })`);
  }
  const copied = (await calls(tab)).flatMap((call) => (call.call === "copy" ? [call.text.split(" ")[0]] : []));
  assert.deepEqual(copied, ["Two", "Refresh", "Refresh"]);
});

test("a time and copy button have room of their own", async () => {
  for (const scene of ["finished", "heard", "task", "everything"] as const) {
    for (const width of [1000, 360]) {
      const { tab } = await host.open(scene, { width, height: 2400 });
      const seen = await tab.run<{ shown: number; covered: string[] }>(`
        const drawn = [...document.querySelectorAll(".stamp")].filter((stamp) => stamp.checkVisibility());
        const others = [...document.querySelectorAll(".log .what, .log .line > *, .log .act, .log .made > *, .from > span")];
        const covered = drawn.flatMap((stamp) => {
          const box = stamp.getBoundingClientRect();
          const isOver = (other) => {
            const { left, right, top, bottom } = other.getBoundingClientRect();
            return left < box.right && right > box.left && top < box.bottom - 0.5 && bottom > box.top + 0.5;
          };
          return others.filter((other) => !other.contains(stamp) && isOver(other)).map((other) => other.className + ": " + other.textContent.slice(0, 40));
        });
        return { shown: drawn.length, covered };
      `);
      assert.ok(seen.shown > 0, scene);
      assert.deepEqual(seen.covered, [], `${scene} at ${width}`);
    }
  }
});

test("a time and copy button come with the answer, and not before", async () => {
  const stamps = "return [...document.querySelectorAll('.stamped .stamp')].map((stamp) => stamp.checkVisibility())";
  const { tab: working } = await host.open("running");
  assert.deepEqual(await working.run<boolean[]>(stamps), []);
  const { tab: done } = await host.open("finished");
  assert.deepEqual(await done.run<boolean[]>(stamps), [true]);
  assert.match(await done.run<string>("return document.querySelector('.stamped').nextElementSibling.innerText"), /^Refresh is now single-flight/);
});

test("a time and copy button show only in the turn you point at, or with the keyboard, and move nothing", async () => {
  const { tab } = await host.open("onItsOwn");
  await tab.run(atRest);
  const shown = "return [...document.querySelectorAll('.stamped .stamp')].map((stamp) => stamp.checkVisibility({ opacityProperty: true }))";
  const places = "return [...document.querySelectorAll('.entry')].map((entry) => entry.getBoundingClientRect().top)";
  const before = await tab.run<number[]>(places);
  assert.deepEqual(await tab.run(shown), [false, false, false]);
  await tab.pointAt(".turn:nth-child(2) .agent .words");
  await tab.until(`return (() => { ${shown} })().join() === "false,true,false"`);
  assert.deepEqual(await tab.run(places), before);
  await tab.pointAt(".turn:last-child .fold");
  await tab.until(`return (() => { ${shown} })().join() === "false,false,false"`);
  await tab.send("Emulation.setFocusEmulationEnabled", { enabled: true });
  await tab.run("document.querySelector('.stamped .copy').focus({ focusVisible: true })");
  await tab.until(`return (() => { ${shown} })().join() === "true,false,false"`);
});

test("a quiet line is close to what is above it, and everything else is evenly apart", async () => {
  const gaps = (tab: Tab) => tab.run<string[]>(`${atRest} ${VISIBLE_GAPS}`);
  const { tab: alone } = await host.open("onItsOwn");
  assert.deepEqual([...new Set(await gaps(alone))].sort(), ["agent agent 32", "agent fold 16", "agent made 16", "fold agent 32", "made fold 16", "you agent 32"]);
  for (const [scene, last] of [["cutOff", "fold other 16"], ["paused", "agent other 16"]] as const) {
    const { tab } = await host.open(scene);
    assert.equal((await gaps(tab)).at(-1), last);
  }
  const { tab: back, scene: heardBack } = await host.open("heardBack");
  assert.deepEqual((await gaps(back)).slice(-3), ["agent fold 16", "fold agent 32", "agent fold 16"]);
  await back.run(`meh.hear({ tell: "live", live: { live: "thinking", summary: "Checking the installer" } }); ${frame}`);
  assert.equal((await gaps(back)).at(-1), "fold now-line 16");
  const tell = teller(back, heardBack);
  await tell({ kind: "user_message", id: "ask", device: "desk", content: [{ type: "text", text: "Which tests?" }] });
  await tell({ kind: "subthread_finished", thread: "01JTHREADLINUX000000000000", title: "Install on Linux", summary: "It installs.", end: "finished", shown: { at: "1.0", title: "Report", kind: "text" } });
  await tell(said("answer", "The updater's."));
  assert.equal(await back.run("return !!document.querySelector('.entry:has(.card, .subthreads) + .stamped + .agent')"), true);
  assert.ok((await gaps(back)).slice(-4).includes("other agent 32"));
  const { tab: asked } = await host.open("timers");
  assert.deepEqual([...new Set(await gaps(asked))].sort(), ["agent fold 16", "agent you 32", "fold agent 32", "you agent 32"]);
});

test("whatever a message starts and ends with, it's as far from its neighbours", async () => {
  const kinds = ["Plain.", "> Quoted", "- One\n- Two", "1. One\n2. Two", "- [ ] To do", "# Large", "## Medium", "### Small", "```ts\nconst a = 1;\n```", "`code`", "| a | b |\n| - | - |\n| 1 | 2 |"];
  const { tab, scene } = await host.open("finished", { height: 4000 });
  const tell = teller(tab, scene);
  for (const [i, text] of kinds.entries()) {
    await tell({ kind: "user_message", id: `ask${i}`, device: "desk", content: [{ type: "text", text: "And this?" }] });
    await tell({ kind: "turn_started" });
    await tell(said(`answer${i}`, text));
    await tell(finished);
  }
  await tab.run(atRest);
  assert.deepEqual(await tab.run<string[]>(SPACING_FAULTS), []);
});

test("what comes after the log is as far apart as in it", async () => {
  const { tab, scene } = await host.open("permissionWithoutNote");
  const [first, second] = scene.permissions!;
  await tab.run(`meh.hear(${JSON.stringify({ tell: "permissions", thread: scene.thread, rows: [{ ...first!, stage: "done" }, second!] })}); ${atRest}`);
  assert.deepEqual([await tab.run(gapAbove(".permissions > .line")), await tab.run(gapAbove(".permissions .permission"))], [16, 32]);
});

test("a timer that woke it is on the line that says how long it worked", async () => {
  const { tab } = await host.open("onItsOwn");
  const lines = await tab.run<string[]>("return [...document.querySelectorAll('.fold:has(> .mark) .act')].map((line) => line.innerText.trim())");
  assert.deepEqual(lines, ["15 minutes passed. Worked for 6s"]);
  assert.equal(await tab.run("return document.querySelectorAll('.log .line:not(.now-line)').length"), 0);
});

test("a card's name shows without pointing at it", async () => {
  const { tab } = await host.open("everything");
  const names = await tab.run<string[]>("return [...document.querySelectorAll('figcaption .name')].map((name) => name.checkVisibility({ opacityProperty: true }) ? '' : name.textContent)");
  assert.ok(names.length > 0);
  assert.deepEqual(names.filter(Boolean), []);
});

test("Latest counts messages, a question has a line of its own, and both stay above what covers the page", async () => {
  const height = 400;
  const { tab, scene } = await host.open("queue", { height });
  const tell = teller(tab, scene);
  await tab.run(`meh.hear({ tell: "inset", bottom: 120, joined: false }); ${frame}`);
  await tab.run(`document.querySelector('.scroll').scrollTop = 0; ${atRest}`);
  const latest = () => tab.run<string>("const b = document.querySelector('.latest'); return b.hidden ? '' : b.innerText.trim()");
  assert.equal(await latest(), "Latest");
  for (let i = 0; i < 4; i++) await tell({ kind: "step", id: `z${i}`, action: "read", subject: `z${i}`, status: "done" });
  assert.equal(await latest(), "Latest");
  await tell({ kind: "replied", id: "y1", content: [{ type: "text", text: "One." }] });
  assert.equal(await latest(), "Latest, 1 new");
  await tell({ kind: "asked", id: "q", question: "Two?", choices: [], pick: null });
  await tab.run(atRest);
  assert.equal(await latest(), "", "the question's line takes its place");
  const [button_, tray] = await tab.run<{ top: number; bottom: number }[]>("return ['.asking-line', '.tray'].map((s) => document.querySelector(s).getBoundingClientRect().toJSON())");
  assert.ok(tray!.bottom <= height - 120 && button_!.bottom <= tray!.top, JSON.stringify([button_, tray]));
  await tab.run(`document.querySelector('.asking-line').click(); ${atRest}`);
  assert.equal(await latest(), "");
  const [card, over] = await tab.run<{ top: number; bottom: number }[]>("return ['.question', '.tray'].map((s) => document.querySelector(s).getBoundingClientRect().toJSON())");
  assert.ok(card!.bottom <= over!.top && over!.bottom <= height - 120, JSON.stringify([card, over]));
});

const pxFromEnd = "const b = document.querySelector('.scroll'); return Math.round(b.scrollHeight - b.scrollTop - b.clientHeight)";
async function wheelUp(tab: Tab, by: number) {
  await tab.run("window.scrolls = new Promise((heard) => document.querySelector('.scroll').addEventListener('scroll', heard, { once: true }))");
  await tab.wheel(".scroll", -by);
  await tab.run(`await window.scrolls; ${frame}`);
}
const back = (by: number) => `document.querySelector(".scroll").scrollTop -= ${by}; ${atRest}`;
const lineShows = "return !document.querySelector('.asking-line').hidden";
const box = (selector: string) => `document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect()`;
const inSight = (selector: string, covered = 120) => `const { top, bottom } = ${box(selector)}; return top >= 0 && bottom <= innerHeight - ${covered}`;

test("a window that grows until all of it shows, and shrinks again, keeps your place", async () => {
  const { tab, scene } = await host.open("answered", { height: 300 });
  await tab.run(`document.querySelector(".scroll").scrollTop = 0; ${atRest}`);
  const top = () => tab.run<number>("return document.querySelector('.scroll').scrollTop");
  const isLatestHidden = () => tab.run<boolean>("return document.querySelector('.latest').hidden");
  for (const height of [1400, 300]) {
    await tab.size(1000, height);
    await tab.run(atRest);
    assert.equal(await isLatestHidden(), height === 1400);
  }
  assert.equal(await top(), 0);
  await tab.size(1000, 1400);
  await tab.run(atRest);
  const paragraphs = Array.from({ length: 60 }, (_, i) => `Paragraph ${i}.`).join("\n\n");
  await teller(tab, scene)({ kind: "agent_message", id: "z1", content: [{ type: "text", text: paragraphs }] });
  await tab.run(atRest);
  assert.ok((await top()) > 0, "all of it showed, so it follows what comes next");
});

test("a page that grows until all of it shows has nothing later to go to", async () => {
  const keepsScrollsQuiet = `addEventListener("scroll", (event) => window.isQuiet && event.stopImmediatePropagation(), true)`;
  const { tab } = await host.open("answered", { before: keepsScrollsQuiet, height: 200 });
  await tab.run(`document.querySelector(".scroll").scrollTop = 0; ${atRest}`);
  const isHidden = "return document.querySelector('.latest').hidden";
  assert.equal(await tab.run(isHidden), false);
  await tab.run("window.isQuiet = true");
  await tab.size(1000, 900);
  await tab.run(atRest);
  assert.equal(await tab.run(isHidden), true);
});

test("a question is the last thing in the thread, above the composer", async () => {
  const { tab } = await host.open("asksInLong");
  await tab.run(`meh.hear({ tell: "inset", bottom: 120, joined: true }); ${atRest}`);
  assert.equal(await tab.run("return document.querySelector('.turn:last-child > :last-child > .question') !== null"), true);
  assert.equal(await tab.run(inSight(".question")), true);
  assert.equal(await tab.run(lineShows), false);
});

test("a drag that starts on a question scrolls the thread, and a tap on its line comes back", async () => {
  const { tab } = await host.open("asksInLong", { width: 375, height: 529, platform: "mobile" });
  await tab.run(`meh.hear({ tell: "inset", bottom: 8, joined: false }); ${atRest}`);
  const top = () => tab.run<number>(`return ${box(".question")}.top`);
  const before = await top();
  await tab.fingers(".question", [{ x: 0, y: -80 }], [{ x: 0, y: 80 }]);
  await tab.run(atRest);
  assert.ok((await top()) > before + 100, `${before} to ${await top()}`);
  await tab.run(back(400));
  assert.equal(await tab.run(lineShows), true);
  assert.equal(await tab.run("return document.querySelector('.asking-line').innerText.trim()"), "How should I fix the 11 that fail?");
  assert.equal(await tab.run("return document.querySelector('.latest').hidden"), true);
  await tab.run(`document.querySelector(".asking-line").click(); ${atRest}`);
  assert.equal(await top(), before);
  assert.equal(await tab.run(lineShows), false);
});

test("what you read stays where it is as a question's line comes and goes", async () => {
  const { tab } = await host.open("asksInLong", { height: 600 });
  await tab.run(`meh.hear({ tell: "inset", bottom: 120, joined: true }); ${atRest}`);
  const moved = await tab.run<number[]>(`
    const box = document.querySelector(".scroll"), entry = document.querySelector(".question"), off = [];
    for (const by of [...Array(12).fill(-40), ...Array(12).fill(40)]) {
      const before = entry.getBoundingClientRect().top, from = box.scrollTop;
      box.scrollTop += by;
      const went = box.scrollTop - from;
      ${frame}
      off.push(Math.abs(before - went - entry.getBoundingClientRect().top));
    }
    return off;`);
  assert.ok(Math.max(...moved) < 1, `${moved}`);
});

test("a question that came before what you see has its line point up, over nothing", async () => {
  const { tab, scene } = await host.open("asksInLong", { height: 500 });
  await tab.run(`meh.hear({ tell: "inset", bottom: 120, joined: true }); ${atRest}`);
  const tell = teller(tab, scene);
  for (let i = 0; i < 9; i++) await tell({ kind: "note", text: `One more thing, ${i}.` });
  await tab.run(`document.querySelector(".log").style.marginBottom = "600px"; ${atRest}`);
  assert.equal(await tab.run("return document.querySelector('.asking-line').matches('.up:not([hidden])')"), true);
  const [end, line] = await tab.run<number[]>(`return [${box("main")}.bottom - parseFloat(getComputedStyle(document.querySelector("main")).paddingBottom), ${box(".asking-line")}.top]`);
  assert.ok(end! <= line!, `${end} ${line}`);
  await tab.run(`document.querySelector(".asking-line").click(); ${atRest}`);
  assert.equal(await tab.run(lineShows), false);
});

test("a slow scroll leaves the end while a question is too far away to be drawn, and its line points to it", async () => {
  const { tab } = await host.open("long", { height: 500, edit: (scene) => {
    const { events, ...rest } = many(16, NOW);
    const at = events.findIndex(({ kind }, i) => i > events.length / 2 && kind === "turn_finished");
    const asked: Event = { seq: 0, at_ms: events[at]!.at_ms, kind: "asked", id: "q", question: "Which one?", choices: ["A", "B"], pick: 0 };
    const unanswered = events.slice(at).filter(({ kind }) => kind !== "user_message");
    Object.assign(scene, rest, { events: [...events.slice(0, at), asked, ...unanswered].map((event, i) => ({ ...event, seq: i + 1 })) });
    scene.summary.seq = scene.events.length;
  } });
  await tab.run(`meh.hear({ tell: "inset", bottom: 120, joined: true }); ${atRest}`);
  const line = () => tab.run<string>("return document.querySelector('.question') ? 'drawn' : document.querySelector('.asking-line:not([hidden])').className");
  const fromEnd = () => tab.run<number>(pxFromEnd);
  assert.equal(await line(), "asking-line up");
  let went = 0;
  for (const by of [2, 4, 8, 12, 12, 12, 12, 8, 6, 4, 4, 2, 2, 2]) {
    await wheelUp(tab, by);
    assert.equal(await fromEnd(), (went += by));
    assert.equal(await line(), "asking-line up");
  }
  await tab.run(atRest);
  assert.equal(await fromEnd(), went);
  assert.equal(await tab.run("return document.querySelector('.latest').hidden"), false);
  await tab.run(`document.querySelector(".latest").click(); ${atRest}`);
  assert.equal(await fromEnd(), 0);
  await tab.run(`document.querySelector(".scroll").scrollTop = 0; ${atRest}`);
  assert.equal(await line(), "asking-line");
});

async function writing() {
  const { tab, scene } = await host.open("long", { height: 700, edit: (scene) => Object.assign(scene, many(3, NOW)) });
  const tell = teller(tab, scene);
  await tell({ kind: "turn_started" });
  await tab.run(atRest);
  const write = (id: string) => tell({ kind: "replied", id, content: [{ type: "text", text: "The tests passed.\n\nHere are the results." }] });
  const top = () => tab.run<number>(`return ${box('[data-key="a2"] p')}.top`);
  return { tab, write, top };
}

test("a slow scroll leaves growing output in place until you return to the end", async () => {
  const { tab, write, top } = await writing();
  const from = await top();
  assert.ok(from > 0 && from < 600);
  let went = 0;
  for (const by of [1, 2, 6, 12, 12, 12, 6]) {
    await wheelUp(tab, by);
    went += by;
    await write(`reply-${went}`);
    assert.equal(await top(), from + went);
    assert.ok(await tab.run<number>(pxFromEnd) > went);
  }
  assert.equal(await tab.run("return document.querySelector('.latest').innerText.trim()"), "Latest, 7 new");
  await tab.run(`const b = document.querySelector(".scroll"); b.scrollTop = b.scrollHeight - b.clientHeight - 1; ${frame}`);
  assert.equal(await tab.run(pxFromEnd), 1);
  await write("almost");
  assert.ok(await tab.run<number>(pxFromEnd) > 1);
  await tab.run(`document.querySelector(".scroll").scrollTop = 1e6; ${frame}`);
  await write("back");
  assert.equal(await tab.run(pxFromEnd), 0);
});

test("a reply leaves the scroll bar where you hold it", async () => {
  const { tab, write, top } = await writing();
  const x = await tab.run<number>("const b = document.querySelector('.scroll'); return (b.clientWidth + b.offsetWidth) / 2");
  const mouse = (type: string, y: number) => tab.send("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons: type === "mouseReleased" ? 0 : 1, clickCount: 1 });
  await mouse("mousePressed", 620);
  await mouse("mouseMoved", 608);
  const gap = await tab.until<number>(pxFromEnd);
  assert.ok(gap > 0 && gap < 48, String(gap));
  const before = await top();
  await write("more");
  await tab.run(atRest);
  assert.equal(await top(), before);
  await mouse("mouseReleased", 608);
});

test("returning to the end counts even when the composer grows before the scroll event", async () => {
  const { tab, write } = await writing();
  await tab.run(back(100));
  await tab.run(`document.querySelector(".scroll").scrollTop = 1e6; meh.hear({ tell: "inset", bottom: 120, joined: true }); ${frame}`);
  await write("more");
  assert.equal(await tab.run(pxFromEnd), 0);
});

test("when content above shrinks past the end, the line you're reading stays put", async () => {
  const { tab, top } = await writing();
  await tab.run(`document.querySelector(".turn").style.paddingBottom = "100px"; ${atRest}`);
  await wheelUp(tab, 20);
  const before = await top();
  await tab.run(`document.querySelector(".turn").style.paddingBottom = "";
    meh.hear({ tell: "inset", bottom: 20, joined: true });
    ${atRest}`);
  assert.equal(await top(), before);
  assert.equal(await tab.run(pxFromEnd), 40);
});

test("the end stays followed as a step folds, the composer changes height and the keyboard opens", async () => {
  const { tab, scene } = await host.open("running", { platform: "mobile", width: 375, height: 240 });
  const end = async () => {
    await tab.run(atRest);
    assert.equal(await tab.run(pxFromEnd), 0);
    assert.equal(await tab.run("return document.querySelector('.latest').hidden"), true);
  };
  await tab.run(`meh.hear({ tell: "inset", bottom: 80, joined: true }); ${unfold} ${frame} ${goingOn}.click(); ${frame} meh.hear({ tell: "latest" });`);
  await end();
  const height = await tab.run<number>("return document.querySelector('.scroll').scrollHeight");
  await tab.run(`${goingOn}.click();`);
  await end();
  assert.ok(await tab.run<number>("return document.querySelector('.scroll').scrollHeight") < height);
  for (const bottom of [120, 119, 32]) {
    await tab.run(`meh.hear({ tell: "inset", bottom: ${bottom}, joined: true });`);
    await end();
  }
  await tab.size(375, 160);
  await end();
  await tab.size(375, 240);
  await end();
  await teller(tab, scene)(said("more", "The limiter works.\n\nI'll check the headers next."));
  await end();
  await tab.run(`const b = document.querySelector(".scroll");
    b.dispatchEvent(new TouchEvent("touchstart", { bubbles: true }));
    b.scrollTop -= 1;
    meh.hear({ tell: "inset", bottom: 120, joined: true });
    ${frame}
    b.dispatchEvent(new TouchEvent("touchend", { bubbles: true }));
    b.scrollTop -= 2;
    ${atRest}`);
  assert.equal(await tab.run(pxFromEnd), 1 + (120 - 32) + 2);
});

test("a question taller than what's seen starts at its top, also once a keyboard takes the room", async () => {
  const much = await host.open("asksMuch", { width: 375, height: 460, platform: "mobile" });
  await much.tab.run(atRest);
  assert.equal(await much.tab.run(inSight(".asks > .needs-you", 0)), true);

  const { tab } = await host.open("asksInLong", { width: 375, height: 529, platform: "mobile" });
  await tab.run(atRest);
  assert.equal(await tab.run(inSight(".question", 0)), true);
  await tab.size(375, 240);
  await tab.run(atRest);
  assert.equal(await tab.run(inSight(".headline", 0)), true);
  await tab.size(375, 529);
  await tab.run(atRest);
  assert.equal(await tab.run(inSight(".question", 0)), true);
  assert.equal(await tab.run("return document.querySelector('.latest').hidden"), true);
});

test("a form that loses its room to a keyboard keeps the field you type in and its button in sight, or else starts at its top", async () => {
  for (const isTyping of [true, false]) {
    const { tab } = await host.open("needsKey", { width: 382, height: 529, platform: "mobile" });
    if (isTyping) await tab.run("document.querySelector('.secret input').focus()");
    await tab.run(atRest);
    await tab.size(382, 176);
    await tab.run(atRest);
    const [form, room] = await tab.run<number[]>("return [document.querySelector('.secret').offsetHeight, innerHeight]");
    assert.ok(form! > room!, `${form} fits in ${room}`);
    for (const part of isTyping ? [".field", ".main"] : [".needs-you"]) assert.equal(await tab.run(inSight(`.secret ${part}`, 0)), true, part);
  }
});

test("you're still at the end when the work folds and a question comes", async () => {
  for (const inset of [0, 120]) {
    const { tab, scene } = await host.open("running", { height: 420 });
    await tab.run(`meh.hear({ tell: "inset", bottom: ${inset}, joined: true }); ${atRest}`);
    const tell = teller(tab, scene);
    for (let i = 0; i < 9; i++) await tell({ kind: "agent_message", id: `n${i}`, content: [{ type: "text", text: "One more thing to know about it." }] });
    await tell({ kind: "asked", id: "q", question: "Two?", choices: ["A", "B", "C"], pick: null });
    await tab.run(atRest);
    assert.equal(await tab.run(lineShows), false);
    assert.equal(await tab.run("return document.querySelector('.latest').hidden"), true);
    await tell({ kind: "answered", id: "q", answer: "A", device: "phone" });
    for (let i = 0; i < 9; i++) await tell({ kind: "agent_message", id: `o${i}`, content: [{ type: "text", text: "One more thing to know about it." }] });
    assert.equal(await tab.run("return document.querySelector('.latest').hidden"), true);
  }
});

test("you're still at the end when the thread gets shorter just before it grows", async () => {
  const lengthen = `document.querySelector(".log").style.marginBottom = "100px"; ${atRest}`;
  const shorten = `
    const box = document.querySelector(".scroll"), top = box.scrollTop;
    document.querySelector(".log").style.marginBottom = "";
    if (box.scrollTop !== top - 100) throw new Error("The browser didn't move the thread.");`;
  const atEnd = "const b = document.querySelector('.scroll'); return b.scrollHeight - b.scrollTop - b.clientHeight <= 1 && document.querySelector('.latest').hidden";

  const asking = await host.open("asksInLong");
  await asking.tab.run(lengthen);
  await asking.tab.run(`${shorten} meh.hear({ tell: "inset", bottom: 120, joined: true }); ${atRest}`);
  assert.equal(await asking.tab.run(lineShows), false);
  assert.equal(await asking.tab.run(atEnd), true);

  const { tab, scene } = await host.open("queue", { height: 300 });
  await tab.run(lengthen);
  const seq = scene.events.length + 1;
  const reply: Event = { seq, at_ms: NOW, kind: "replied", id: "long", content: [{ type: "text", text: Array(9).fill("One more thing to know about it.").join("\n\n") }] };
  await tab.run(`${shorten} meh.hear({ tell: "append", event: ${JSON.stringify(reply)}, summary: ${JSON.stringify({ ...scene.summary, seq })} }); ${atRest}`);
  assert.equal(await tab.run(atEnd), true);
});

test("an answer waits above the composer while the agent finishes what it's saying", async () => {
  const { tab, scene } = await host.open("question");
  const tell = teller(tab, scene);
  await tell({ kind: "answered", id: "q1", answer: "Keep the macros on 0.8 for now", device: "phone", queued: true });
  const tray = () => tab.run<string>("const t = document.querySelector('.tray'); return t.hidden ? '' : t.innerText.replace(/\\s+/g, ' ').trim()");
  assert.equal(await tray(), "Keep the macros on 0.8 for now How should I handle it?");
  assert.deepEqual(await tab.run("return [...document.querySelectorAll('.tray button')].map((b) => b.title)"), ["Send now"]);
  assert.equal(await tab.run("return document.querySelectorAll('.log .asked').length"), 0);
  assert.equal(await tab.run("return [...document.querySelectorAll('.turn:last-child .fold-status')].at(-1).innerText.trim()"), "Thinking");
  await tell(said("m9", "I'd keep 0.8."));
  await tell(finished);
  await tell({ kind: "delivered", messages: [], answers: ["q1"] });
  assert.equal(await tray(), "");
  assert.match(await tab.run("return document.querySelector('.log').innerText.replace(/\\s+/g, ' ')"), /I'd keep 0\.8\..*How should I handle it\?.* Keep the macros on 0\.8 for now$/);
});

test("an answer you give while you read back takes you to it", async () => {
  const { tab, scene } = await host.open("asksInLong");
  await tab.run(back(400));
  await tab.run(`document.querySelector(".option").click(); ${atRest}`);
  await teller(tab, scene)({ kind: "answered", id: "q1", answer: "Check them against the dev database", device: "phone" });
  assert.equal(await tab.run("return document.querySelector('.latest').hidden"), true);
  const [answer, end] = await tab.run<number[]>("return ['.you:has(.asked)', '.scroll'].map((s) => document.querySelector(s).getBoundingClientRect().bottom)");
  assert.ok(answer! > 0 && answer! <= end!, `${answer} of ${end}`);
});

test("a number typed while a question is out of sight goes to it", async () => {
  const { tab } = await host.open("asksInLong");
  await tab.run(back(900));
  await tab.run(`meh.hear({ tell: 'choose', number: 9 }); ${atRest}`);
  assert.equal(await tab.run(lineShows), true);
  await tab.run(`meh.hear({ tell: 'choose', number: 2 }); ${atRest}`);
  assert.equal(await tab.run(inSight(".option.chosen", 0)), true);
});

test("the composer's number and words answer too, and a key it warns about is in sight", async () => {
  const { tab } = await host.open("asksInLong");
  const answers = () => tab.run<string[]>("return posted.filter((m) => m.call === 'answer').map((m) => m.text)");
  await tab.run(back(900));
  await tab.run(`meh.hear({ tell: "reply", text: "the password is hunter2" }); ${atRest}`);
  assert.deepEqual(await answers(), []);
  assert.equal(await tab.run(inSight(".warning", 0)), true);
  await tab.run("document.querySelector('.warning .main').click(); meh.hear({ tell: 'reply', text: '3' })");
  assert.deepEqual(await answers(), ["Leave `billing` on 0.8"]);
});

const asksThis = (question: string) => ({
  edit: (scene: Scene) => void Object.assign(scene.events.findLast((event) => event.kind === "asked")!, { question }),
});
const asksIn = "return [...document.querySelectorAll('.asks .md > *')].map((block) => [block.className, block.innerText.trim()])";
const WHY = "The build needs a database now, and CI has none, so every query has to be checked some other way before anything is merged. Nothing in CI has changed yet, and it can wait.";

test("typing more under a tall question you've read to its end doesn't move it", async () => {
  const { tab } = await host.open("asksMuch", { height: 500 });
  const inset = (bottom: number) => tab.run(`meh.hear({ tell: "inset", bottom: ${bottom}, joined: false }); ${atRest}`);
  await inset(100);
  await tab.run(`document.querySelector(".latest").click(); ${atRest}`);
  await inset(123);
  assert.equal(await tab.run(inSight(".option:last-child", 123)), true);
});

test("what's asked is set apart from the paragraph it's in", async () => {
  const cases: [string, [string, string][]][] = [
    [`${WHY} Which will you do?\n\n**One:** wait.`, [["", WHY], ["headline", "Which will you do?"], ["", "One: wait."]]],
    [`**Which will you do?** ${WHY}`, [["headline", "Which will you do?"], ["", WHY]]],
    [`**${WHY} Which will you do?**`, [["", WHY], ["headline", "Which will you do?"]]],
    [`${WHY}\nIs \`a? b\` right?\nI think so.`, [["", WHY], ["headline", "Is a? b right?"], ["", "I think so."]]],
    ["Tell me the branch.", [["lead", "Tell me the branch."]]],
    [WHY, [["", WHY]]],
  ];
  for (const [question, blocks] of cases) {
    const { tab } = await host.open("question", asksThis(question));
    assert.deepEqual(await tab.run(asksIn), blocks);
    assert.equal(await tab.run("return document.querySelectorAll('.asks p:not(.headline) > strong').length"), question.includes("**One:**") ? 1 : 0);
  }
});

test("a link beside what's asked still opens", async () => {
  const { tab } = await host.open("question", asksThis(`${WHY} See [the plan](https://example.com/plan). Which will you do? Or read [the log](https://example.com/log).`));
  await tab.run("document.querySelectorAll('.asks .link').forEach((link) => link.click())");
  const opened = (await calls(tab)).flatMap((call) => (call.call === "openLink" ? [call.url] : []));
  assert.deepEqual(opened, ["https://example.com/plan", "https://example.com/log"]);
});

test("a link to a local page names the device it is on", async () => {
  const { tab, scene } = await host.open("finished");
  await teller(tab, scene)(said("url", "It runs at http://localhost:3000, `http://localhost:3000/b` and [here](http://127.0.0.1:8080/a). Or https://localhost:8443/c. Not https://example.com."));
  const last = () => tab.run<string>("return document.querySelector('.turn:last-child').innerText");
  const isOn = (name: string | null, localHost: string | null) =>
    tab.run(`meh.hear(${JSON.stringify({ tell: "computer", name, isOffline: false, localHost, opensPorts: true })})`);
  assert.match(await last(), /It runs at http:\/\/localhost:3000,/);
  await isOn("linux-02", "linux-02.meh.localhost");
  assert.match(await last(), /at linux-02\.meh\.localhost:3000, .* and here \(linux-02\.meh\.localhost:8080\/a\)\. Or .*localhost:8443\/c on linux-02\. Not https:\/\/example\.com\./);
  await isOn(null, "desk.meh.localhost");
  assert.match(await last(), /at desk\.meh\.localhost:3000, .* and here\. Or .*localhost:8443\/c\. Not/);
});

test("only turns near the window have elements, and what you left comes back as it was", async () => {
  const scene = many(800, NOW);
  const { tab } = await host.open("long", { edit: (one) => Object.assign(one, scene) });
  const built = () => tab.run<number[]>("return [document.querySelectorAll('.turn').length, document.querySelectorAll('*').length]");
  const [turns, elements] = await built();
  assert.ok(turns! < 12 && elements! < 2000, `${turns} turns, ${elements} elements`);
  await tab.run(`${unfold} ${frame}`);
  await tab.run("const b = document.querySelector('.scroll'); for (let i = 0; i < 60; i++) { b.scrollTop -= 700; await new Promise(requestAnimationFrame) }");
  await tab.run(atRest);
  const [seen] = await built();
  assert.ok(seen! < 16, `${seen} turns`);
  assert.equal(await tab.run("const at = document.elementFromPoint(500, 450).closest('.turn'); return at.classList.contains('far')"), false);
  await tab.run(`document.querySelector('.latest').click(); ${frame}`);
  assert.equal(await tab.run("return document.querySelector('.turn:last-child .fold .act').getAttribute('aria-expanded')"), "true");
  assert.deepEqual(tab.errors, []);
});

test("a screen reader hears turns end, questions and failures, and no steps", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  const aloud = () => tab.run<string>("return document.querySelector('.aloud[role=status]').textContent");
  assert.deepEqual(await tab.run("const log = document.querySelector('.log'); return [log.getAttribute('role'), log.getAttribute('aria-label')]"), ["log", "Conversation"]);
  await tell({ kind: "step", id: "z", action: "read", subject: "z", status: "done" });
  assert.equal(await aloud(), "");
  await tell({ kind: "asked", id: "q", question: "Which one?", choices: [], pick: null });
  assert.equal(await aloud(), "Claude needs you. Which one?");
  await tell({ kind: "turn_finished", outcome: "failed", error: "It broke.", usage });
  assert.equal(await aloud(), "The turn failed. It broke.");
});

test("your message is as wide as its longest line, also after the window changes size", async () => {
  const long = "Add a search field to the settings page. It should find a setting by its name and by what it does, and keep the search in the address.";
  const { tab } = await host.open("queue", {
    edit: (scene) => {
      const first = scene.events.find((event) => event.kind === "user_message")!;
      Object.assign(first, { content: [{ type: "text", text: long }] });
    },
  });
  const sides = `
    const what = document.querySelector(".you .what");
    const range = document.createRange();
    range.selectNodeContents(what.querySelector("p"));
    const lines = [...range.getClientRects()];
    const box = what.getBoundingClientRect();
    return { lines: new Set(lines.map(({ top }) => top)).size, left: Math.min(...lines.map(({ left }) => left)) - box.left, right: box.right - Math.max(...lines.map(({ right }) => right)) };`;
  for (const width of [900, 420, 900]) {
    await tab.size(width, 800);
    await tab.run(`${frame}`);
    const { lines, left, right } = await tab.run<{ lines: number; left: number; right: number }>(sides);
    assert.ok(lines > 1, `${width}: ${lines} line`);
    assert.ok(right >= left && right - left <= 1, `${width}: ${left} on the left, ${right} on the right`);
  }
});

test("what's done and what isn't in a list are told apart, also to someone who can't see it", async () => {
  const { tab } = await host.open("everything", { height: 5000 });
  const marks = await tab.run<string[]>(`return [...document.querySelectorAll(".agent .task .mark")].map((mark) => mark.getAttribute("role") + " " + mark.getAttribute("aria-label"))`);
  assert.deepEqual([...new Set(marks)].sort(), ["img Done", "img Not done"]);
});

test("what's beside a question and a queued message lines up with it, and never touches it", async () => {
  const asked = await host.open("asksInLong");
  await asked.tab.run(`document.querySelector(".scroll").scrollTop -= 900; ${frame}`);
  const line = await asked.tab.run<number[]>(`const all = [...document.querySelectorAll(".asking-line > *")].map((node) => node.getBoundingClientRect()); return all.slice(1).map((at, i) => at.left - all[i].right)`);
  assert.equal(line.length, 2);
  assert.ok(line.every((gap) => gap >= 8), `${line}`);

  const { tab } = await host.open("queue");
  const rows = await tab.run<number[]>(`
    const middle = ({ top, bottom }) => (top + bottom) / 2;
    const words = (node) => { const range = document.createRange(); range.selectNodeContents(node); return range.getClientRects()[0] };
    return [...document.querySelectorAll(".tray li")].map((row) => Math.abs(middle(words(row.querySelector(".tray-said"))) - middle(row.querySelector(".tray-actions button").getBoundingClientRect())));`);
  assert.equal(rows.length, 3);
  assert.ok(rows.every((off) => off < 1), `${rows}`);
});

test("what a step printed is asked for when it opens, once, and can be asked for again if it didn't come", async () => {
  const { tab } = await host.open("failure");
  const wanted = () => tab.run<number[]>("return posted.filter((m) => m.call === 'needStep').map((m) => m.seq)");
  const step = `[...document.querySelectorAll(".steps .step-line")].find((b) => b.textContent.includes("bun test"))`;
  const output = () => tab.run<string>("return document.querySelector('.output').textContent");
  await tab.run(`${unfold} ${frame}`);
  assert.deepEqual(await wanted(), []);
  await tab.run(`window.kept = steps; window.steps = {}; ${step}.click(); ${frame}`);
  assert.match(await output(), /^\$ bun test.*Couldn't load content\. Try again$/s);
  await tab.run(`window.steps = kept; ${button("Try again")}.click(); ${frame}`);
  assert.match(await output(), /Cannot find module "sharp"/);
  await tab.run(`${step}.click(); ${frame} ${step}.click(); ${frame}`);
  assert.match(await output(), /Cannot find module "sharp"/);
  assert.equal((await wanted()).length, 2);
});

test("an expanded step with widget metadata renders the widget and toggles original output", async () => {
  const { tab } = await host.open("failure");
  const step = `[...document.querySelectorAll(".steps .step-line")].find((b) => b.textContent.includes("bun test"))`;
  await tab.run(`${unfold} ${frame}`);
  await tab.run(`
    const seq = Object.keys(steps).map(Number).find((k) => steps[k]?.subject?.includes("bun test"));
    window.widgets[seq] = {
      title: "MEH-4812 · TypeError",
      link: { label: "Open in Sentry", url: "https://acme.sentry.io/issues/4812" },
      blocks: [
        { block: "stats", stats: [{ label: "Events", value: "1.4k", tone: "bad" }, { label: "Users", value: "84" }] },
        { block: "facts", rows: [["Release", "0.4.2"]] },
        { block: "rows", rows: [{ title: "GET /v2/threads", mono: true, detail: "http.server", says: "1.2 s", indent: 1, tone: "warn" }] },
      ],
    };
    ${step}.click();
    ${frame}
  `);
  const widgetText = await tab.run<string>("return document.querySelector('.output .widget')?.innerText ?? ''");
  assert.match(widgetText, /MEH-4812 · TypeError/);
  assert.match(widgetText, /1\.4k/);
  assert.match(widgetText, /Release/);
  assert.match(widgetText, /GET \/v2\/threads/);

  await tab.run(`document.querySelector('.widget-link').click(); ${frame}`);
  const opened = await tab.run<string[]>("return posted.filter((m) => m.call === 'openLink').map((m) => m.url)");
  assert.deepEqual(opened, ["https://acme.sentry.io/issues/4812"]);

  await tab.run(`document.querySelector('.widget-step-foot .widget-foot-btn').click(); ${frame}`);
  const rawText = await tab.run<string>("return document.querySelector('.output')?.innerText ?? ''");
  assert.match(rawText, /Cannot find module "sharp"/);
  assert.match(rawText, /Show widget/);

  await tab.run(`document.querySelector('.widget-step-foot .widget-foot-btn').click(); ${frame}`);
  assert.ok(await tab.run<boolean>("return !!document.querySelector('.output .widget')"));
  assert.match(await tab.run<string>("return document.querySelector('.widget-shelf .widget')?.innerText ?? ''"), /MEH-4812/);
});

test("tool widgets surface in a turn shelf with compact switcher, disclosure, copyable facts, row links, and original output", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  const issueS = {
    title: "MEH-S · couldn't delete what's left of worktrees",
    link: { label: "Open in Sentry", url: "https://acme.sentry.io/issues/1" },
    blocks: [
      { block: "stats" as const, stats: [{ label: "Events", value: "23" }, { label: "Users", value: "1" }, { label: "Status", value: "Unresolved", detail: "escalating", tone: "bad" as const }] },
      {
        block: "facts" as const,
        rows: [
          ["Culprit", "drop_glue<T>"],
          ["Location", "crates/mehd/src/outpost/janitor.rs:201"],
          ["Release", "meh@0.4.0"],
          ["Last seen", "2026-12-28 16:26 UTC"],
          ["Project", "meh"],
          ["Environment", "stable"],
        ] as [string, string][],
        code: ["Culprit", "Location", "Release"],
      },
    ],
  };
  const searchWidget = {
    title: "6 issues · is:unresolved",
    link: { label: "Open in Sentry", url: "https://acme.sentry.io/issues/?query=is%3Aunresolved" },
    blocks: [
      {
        block: "rows" as const,
        rows: Array.from({ length: 6 }, (_, i) => ({
          title: `Issue ${i + 1}`,
          tone: "bad" as const,
          mono: false,
          detail: `MEH-${i + 1} · meh`,
          indent: 0,
          says: `${10 - i} events · 1 user`,
          url: `https://acme.sentry.io/issues/${i + 1}`,
        })),
      },
      { block: "quiet" as const, text: "Showing 6 of 24 issues." },
    ],
  };

  await tell(said("m-before", "Finished earlier turn."));
  await tell(finished);
  await tell({ kind: "user_message", id: "u-sentry", device: "desk", content: [{ type: "text", text: "Show latest Sentry issues" }] });
  await tell({ kind: "turn_started" });
  const stepOneSeq = scene.events.length + 5;
  const stepOne = {
    kind: "step" as const,
    id: "sentry-1",
    action: "other" as const,
    subject: "sentry_get_issue_details",
    status: "done" as const,
    result: [{ type: "text" as const, text: "{\"shortId\":\"MEH-S\",\"events\":23}" }],
  };
  await tab.run(`window.steps[${stepOneSeq}] = ${JSON.stringify(stepOne)};`);
  await tell(stepOne, {}, 0, issueS);
  assert.equal(await tab.run("return document.querySelectorAll('.turn:last-child .widget-shelf .widget-switcher').length"), 0);
  assert.match(await tab.run("return document.querySelector('.turn:last-child .widget-shelf .widget')?.innerText ?? ''"), /MEH-S/);
  assert.equal(await tab.run("return document.querySelectorAll('.turn:last-child .widget-shelf .widget-fact').length"), 4);

  await tab.run(`posted.length = 0; document.querySelector('.turn:last-child .widget-shelf .widget-fact .copy').click(); ${frame}`);
  assert.deepEqual(
    await tab.run("return posted.filter((m) => m.call === 'copy').map((m) => m.text)"),
    ["drop_glue<T>"],
  );

  await tell(
    { kind: "step", id: "sentry-2", action: "other", subject: "sentry_search_issues", status: "done" },
    {},
    0,
    searchWidget,
  );
  await tell(said("m-sentry", "Checked both issues."));
  await tell(finished);

  assert.equal(await tab.run("return document.querySelector('.turn:last-child .fold .act').getAttribute('aria-expanded')"), "false");
  assert.deepEqual(
    await tab.run("return [document.querySelector('.turn:last-child .widget-switcher-label')?.textContent, document.querySelector('.turn:last-child .widget-switcher-count')?.textContent]"),
    ["6 issues", "2 of 2"],
  );
  assert.equal(await tab.run("return document.querySelectorAll('.turn:last-child .widget-shelf .widget-row').length"), 4);
  assert.match(await tab.run<string>("return document.querySelector('.turn:last-child .widget-shelf')?.innerText ?? ''"), /Showing 6 of 24 issues/);

  await tab.run(`posted.length = 0; document.querySelector('.turn:last-child .widget-shelf .widget-row.is-link').click(); ${frame}`);
  assert.deepEqual(
    await tab.run("return posted.filter((m) => m.call === 'openLink').map((m) => m.url)"),
    ["https://acme.sentry.io/issues/1"],
  );

  const topBeforeExpand = await tab.run<number>("return Math.round(document.querySelector('.turn:last-child .widget-shelf').getBoundingClientRect().top)");
  await tab.run(`document.querySelector('.turn:last-child .widget-shelf .widget-foot-btn').click(); ${frame}`);
  assert.equal(await tab.run("return document.querySelectorAll('.turn:last-child .widget-shelf .widget-row').length"), 6);
  assert.equal(await tab.run("return document.querySelector('.turn:last-child .widget-shelf .widget').classList.contains('is-expanded')"), true);
  const topAfterExpand = await tab.run<number>("return Math.round(document.querySelector('.turn:last-child .widget-shelf').getBoundingClientRect().top)");
  assert.ok(topAfterExpand >= 0 && Math.abs(topAfterExpand - topBeforeExpand) <= 2, `top moved from ${topBeforeExpand} to ${topAfterExpand}`);

  const order = await tab.run<string[]>(
    "return [...document.querySelectorAll('.turn:last-child > .entry')].map((el) => el.classList.contains('fold') ? 'fold' : el.querySelector('.widget-shelf') ? 'shelf' : el.classList.contains('agent') ? 'agent' : 'other').filter((k) => k !== 'other')",
  );
  assert.deepEqual(order, ["fold", "shelf", "agent"]);

  await tab.run(`
    posted.length = 0;
    document.querySelector('.turn:last-child .widget-picker-trigger').click();
    ${frame}
    document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    ${frame}
  `);
  assert.equal(await tab.run("return !!document.querySelector('.turn:last-child .widget-picker')"), false);
  assert.deepEqual(await tab.run("return posted.filter((m) => m.call === 'key').map((m) => m.key)"), []);
  assert.deepEqual(await tab.run("return posted.filter((m) => m.call === 'closable').map((m) => m.on)"), [true, false]);

  await tab.run(`
    const prev = document.querySelector('.turn:last-child .widget-nav[aria-label="Previous widget"]');
    prev.focus();
    prev.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true }));
    ${frame}
  `);
  assert.equal(await tab.run("return document.querySelector('.turn:last-child .fold .act').getAttribute('aria-expanded')"), "false");
  assert.match(await tab.run("return document.querySelector('.turn:last-child .widget-shelf .widget')?.innerText ?? ''"), /MEH-S/);
  assert.equal(await tab.run("return document.activeElement?.classList.contains('widget-picker-trigger')"), true);

  await tab.run(`
    window.pinnedWidgetNode = document.querySelector('.turn:last-child .widget-shelf .widget');
    document.querySelector('.turn:last-child .widget-shelf .widget-link').focus();
  `);
  await tell(
    { kind: "step", id: "sentry-3", action: "other", subject: "sentry_get_issue_details", status: "done" },
    {},
    0,
    { title: "MEH-Z · later arrival", blocks: [{ block: "quiet", text: "arrived" }] },
  );
  assert.equal(await tab.run("return document.querySelector('.turn:last-child .widget-shelf .widget') === window.pinnedWidgetNode"), true);
  assert.equal(await tab.run("return document.activeElement?.classList.contains('widget-link')"), true);

  await tab.run(`document.querySelector('.turn:last-child .widget-shelf .widget-raw-toggle').click(); ${frame}`);
  assert.match(await tab.run<string>("return document.querySelector('.turn:last-child .widget-shelf')?.innerText ?? ''"), /"shortId":"MEH-S"/);
  assert.equal(await tab.run("return document.activeElement?.textContent"), "Show widget");
  await tab.run(`document.querySelector('.turn:last-child .widget-shelf .widget-raw-toggle').click(); ${frame}`);
  assert.match(await tab.run<string>("return document.querySelector('.turn:last-child .widget-shelf .widget')?.innerText ?? ''"), /MEH-S/);

  await tab.run(`
    const trigger = document.querySelector('.turn:last-child .widget-picker-trigger');
    trigger.focus();
    trigger.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
    ${frame}
  `);
  assert.match(await tab.run("return document.querySelector('.turn:last-child .widget-shelf .widget')?.innerText ?? ''"), /6 issues/);
  assert.equal(await tab.run("return document.querySelectorAll('.turn:last-child .widget-shelf .widget-row').length"), 6);

  await tab.run(`
    meh.hear({
      tell: "load",
      thread: ${JSON.stringify(scene.thread)},
      summary: { ...${JSON.stringify(scene.summary)}, seq: 5 },
      events: [
        { seq: 1, at_ms: 1000, kind: "user_message", id: "u1", device: "desk", content: [{ type: "text", text: "Check Sentry" }] },
        { seq: 2, at_ms: 1100, kind: "turn_started" },
        { seq: 3, at_ms: 1200, kind: "skipped", last: 4, steps: 2, failed: 0 },
        { seq: 5, at_ms: 1300, kind: "agent_message", id: "a1", content: [{ type: "text", text: "Here it is." }] },
      ],
      widgets: { "3": ${JSON.stringify(issueS)} },
      place: null,
      sending: [],
      picturesHere: [],
    });
    ${frame}
  `);
  assert.equal(await tab.run("return document.querySelectorAll('.widget-shelf .widget-switcher').length"), 0);
  assert.match(await tab.run("return document.querySelector('.widget-shelf .widget')?.innerText ?? ''"), /MEH-S/);

  const narrow = await host.open("running", { width: 390, height: 760 });
  const narrowTell = teller(narrow.tab, narrow.scene);
  await narrowTell(said("m0", "Done."));
  await narrowTell(finished);
  await narrowTell({ kind: "user_message", id: "u-many", device: "desk", content: [{ type: "text", text: "Check all issues" }] });
  await narrowTell({ kind: "turn_started" });
  for (let i = 1; i <= 10; i++) {
    await narrowTell(
      { kind: "step", id: `many-${i}`, action: "other", subject: "sentry", status: "done" },
      {},
      0,
      { title: `MEH-${i} · issue number ${i}`, blocks: [{ block: "quiet", text: `detail ${i}` }] },
    );
  }
  assert.deepEqual(
    await narrow.tab.run("return [document.querySelector('.turn:last-child .widget-switcher-label')?.textContent, document.querySelector('.turn:last-child .widget-switcher-count')?.textContent]"),
    ["MEH-10", "10 of 10"],
  );

  await narrow.tab.run(`
    document.querySelector('.turn:last-child .widget-picker-trigger').click();
    ${frame}
    const search = document.querySelector('.turn:last-child .widget-picker-search');
    search.value = 'MEH-9';
    search.dispatchEvent(new Event('input', { bubbles: true }));
    ${frame}
  `);
  assert.equal(await narrow.tab.run("return document.querySelectorAll('.turn:last-child .widget-picker-option').length"), 1);
  await narrow.tab.run(`document.querySelector('.turn:last-child .widget-picker-option').click(); ${frame}`);

  await narrowTell(
    { kind: "step", id: "many-11", action: "other", subject: "sentry", status: "done" },
    {},
    0,
    { title: "MEH-11 · issue number 11", blocks: [{ block: "quiet", text: "detail 11" }] },
  );
  assert.deepEqual(
    await narrow.tab.run("return [document.querySelector('.turn:last-child .widget-switcher-label')?.textContent, document.querySelector('.turn:last-child .widget-switcher-count')?.textContent]"),
    ["MEH-9", "9 of 11"],
  );
});

test("live thoughts stay across tool gaps below the work line while muted status runs on the right", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  const now = () => tab.run<string | undefined>("return document.querySelector('.now-line')?.innerText.replace(/\\s+/g, ' ').trim()");
  const thoughtText = () => tab.run<string | undefined>("const node = document.querySelector('.now-thought'); return node && !node.hidden ? node.innerText.trim() || undefined : undefined");
  const inlineStatus = () => tab.run<string | undefined>("const node = [...document.querySelectorAll('.turn:last-child .fold-status')].at(-1); return node && !node.hidden ? node.innerText.trim() || undefined : undefined");
  const foldTop = () => tab.run<number>("return Math.round([...document.querySelectorAll('.turn:last-child .fold')].at(-1).getBoundingClientRect().top)");
  const layout = () => tab.run<{ thoughtHeight: number; clampedHeight: number; hasStatusRow: boolean }>(
    "const thought = document.querySelector('.now-thought'); const text = document.querySelector('.now-thought-text'); return { thoughtHeight: Math.round(thought.getBoundingClientRect().height), clampedHeight: Math.round(text.getBoundingClientRect().height), hasStatusRow: !!document.querySelector('.now-status') };",
  );
  await tell({ kind: "step", id: "s2", action: "run", subject: "npm test -- login", status: "done" });
  assert.equal(await thoughtText(), undefined);
  assert.equal(await now(), undefined);
  assert.equal(await inlineStatus(), "Thinking");
  const topBefore = await foldTop();
  await tab.run(`meh.hear({ tell: "live", live: { live: "thinking", summary: "Checking the retry handler" } }); ${frame}`);
  assert.equal(await thoughtText(), "Checking the retry handler");
  assert.equal(await inlineStatus(), undefined);
  assert.equal(await now(), "Checking the retry handler");
  assert.equal(await foldTop(), topBefore);
  const shortBox = await layout();
  assert.equal(shortBox.thoughtHeight, 21);
  assert.equal(shortBox.hasStatusRow, false);
  await tab.run(`meh.hear({ tell: "live", live: { live: "thinking" } }); ${frame}`);
  assert.equal(await thoughtText(), "Checking the retry handler");
  assert.equal(await inlineStatus(), undefined);
  await tab.run(`meh.hear({ tell: "live", live: { live: "thinking", summary: "Comparing the two layouts" } }); ${frame}`);
  assert.equal(await thoughtText(), "Comparing the two layouts");
  assert.equal(await inlineStatus(), undefined);
  await tell({ kind: "step", id: "e1", action: "edit", subject: "web/detail-v4.html", status: "running" });
  assert.equal(await thoughtText(), "Comparing the two layouts");
  assert.equal(await inlineStatus(), "Editing detail-v4.html");
  assert.equal(await foldTop(), topBefore);
  const longThought = "Axis tick formatting needs contextual adaptation where short durations display timestamps while extended periods switch to dates, and hover tooltips require combined date-time formatting for intermediate bucket resolutions. Chart rendering requires replacing text-stamped release markers with crisp symbols across every series.";
  await tab.run(`meh.hear({ tell: "live", live: { live: "thinking", summary: ${JSON.stringify(longThought)} } }); ${frame}`);
  const longBox = await layout();
  assert.equal(longBox.thoughtHeight, 63);
  assert.ok(longBox.clampedHeight <= 63, `clamped thought height ${longBox.clampedHeight} exceeded 3 rows`);
  assert.equal(await foldTop(), topBefore);
  await tab.run(`meh.hear({ tell: "live", live: { live: "thinking", summary: "Comparing the two layouts" } }); ${frame}`);
  assert.deepEqual(await layout(), shortBox);
  await tell({ kind: "step", id: "e2", action: "edit", subject: "web/style.css", status: "running" });
  assert.equal(await thoughtText(), "Comparing the two layouts");
  assert.equal(await inlineStatus(), "Editing a file");
  await tell({ kind: "step", id: "e1", action: "edit", subject: "web/detail-v4.html", status: "done" });
  await tell({ kind: "step", id: "e2", action: "edit", subject: "web/style.css", status: "done" });
  assert.equal(await thoughtText(), "Comparing the two layouts");
  assert.equal(await inlineStatus(), undefined);
  await tell({ kind: "step", id: "r1", action: "read", subject: "crates/mehd/src/session.rs", status: "running" });
  assert.equal(await thoughtText(), "Comparing the two layouts");
  assert.equal(await inlineStatus(), "Reading session.rs");
  await tell({ kind: "step", id: "r1", action: "read", subject: "crates/mehd/src/session.rs", status: "done" });
  await tab.run(`meh.hear({ tell: "live", live: { live: "thinking", summary: "Drafting the answer" } }); ${frame}`);
  assert.equal(await thoughtText(), "Drafting the answer");
  assert.equal(await inlineStatus(), undefined);
  await tell(said("m9", "All fixed."));
  assert.equal(await thoughtText(), undefined);
  assert.equal(await now(), undefined);
  assert.equal(await inlineStatus(), "Thinking");
  await tell(finished);
  assert.equal(await now(), undefined);
  assert.equal(await inlineStatus(), undefined);
});

test("a command still running after an interim message stays expandable under Working for", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  await tell(said("m-mid", "Still waiting on the login tests."));
  const lastFold = await tab.run<{ disabled: boolean; status: string }>(
    `const fold = [...document.querySelectorAll(".turn:last-child .fold")].at(-1);
     return { disabled: fold.querySelector(".act").disabled, status: fold.querySelector(".fold-status").innerText.trim() };`,
  );
  assert.deepEqual(lastFold, { disabled: false, status: "Running a command" });
  await tab.run(`[...document.querySelectorAll(".turn:last-child .fold .act")].at(-1).click(); ${frame}`);
  assert.match(await tab.run(`return ${goingOn}.innerText.replace(/\\s+/g, " ").trim()`), /^Running npm test -- login \d\ds$/);
  assert.equal(await tab.run("return document.querySelectorAll('.now-line').length"), 0);
  await tell({ kind: "step", id: "s2", action: "run", subject: "npm test -- login", status: "done" });
  await tell(said("m-end", "All login tests pass."));
  await tell(finished);
  assert.equal(await tab.run("return [...document.querySelectorAll('.turn:last-child .fold')].at(-1).querySelector('.fold-status').hidden"), true);
});

test("a finished subthread's shown delivery chip opens that thing directly without opening only the thread", async () => {
  const { tab, scene } = await host.open("heardBack");
  const tell = teller(tab, scene);
  const subthread = "01JTHREADCRITIC00000000000";
  await tell({
    kind: "subthread_finished",
    thread: subthread,
    title: "Fresh critic: play it, judge it",
    summary: "[Report](~/.local/share/holdouts-models/critic/report.md) is ready.",
    end: "finished",
    shown: { at: "12.0", title: "Critic report", kind: "text" },
  });
  const chip = await tab.run<{ text: string; hidden: boolean; links: number }>(
    `const row = [...document.querySelectorAll(".subthreads .subthread")].at(-1);
     const button = row.querySelector(".subthread-file");
     return { text: button.innerText.trim(), hidden: button.hidden, links: row.querySelectorAll("p .link").length };`,
  );
  assert.deepEqual(chip, { text: "Critic report", hidden: false, links: 0 });
  await tab.run(`posted.length = 0; [...document.querySelectorAll(".subthreads .subthread")].at(-1).querySelector(".subthread-file").click();`);
  assert.deepEqual(await tab.run("return posted.map(({ token, thread, ...rest }) => rest)"), [
    { call: "openSubthreadThing", subthread, at: { seq: 12, index: 0 }, title: "Critic report", kind: "text" },
  ]);
  await tab.run(`posted.length = 0; [...document.querySelectorAll(".subthreads .subthread")].at(-1).querySelector(".title").click();`);
  assert.deepEqual(await tab.run("return posted.map(({ token, thread, ...rest }) => rest)"), [
    { call: "openPanel", name: "thread", detail: subthread },
  ]);
});

test("a named shown picture opened on its own copies and saves its block, and nested prose resolves siblings", async () => {
  const { tab, scene } = await host.open("heardBack");
  await tab.run(`
    meh.hear({
      tell: "only",
      thread: ${JSON.stringify(scene.thread)},
      hasExpired: false,
      at: { seq: 12, index: 1 },
      block: { type: "image", mime: "image/png", data: { text: "" }, name: "sheets/21.png" },
    });
    ${atRest}
  `);
  await tab.run(`posted.length = 0; document.querySelector(".viewer-bar button[title='Copy']").click(); document.querySelector(".viewer-bar button[title='Save']").click();`);
  assert.deepEqual(await tab.run("return posted.map(({ token, thread, ...rest }) => rest)"), [
    { call: "copyBlock", block: { seq: 12, index: 1 } },
    { call: "saveBlock", block: { seq: 12, index: 1 } },
  ]);

  await tab.run(`
    meh.hear({
      tell: "only",
      thread: ${JSON.stringify(scene.thread)},
      hasExpired: false,
      at: { seq: 12, index: 0 },
      block: { type: "resource", uri: "meh://shown/docs/report.md", mime: "text/markdown", data: { text: "See [sheet](../sheets/21.png)." } },
      beside: [{ path: "sheets/21.png", at: { seq: 12, index: 1 } }],
    });
    ${atRest}
  `);
  await tab.run(`posted.length = 0; document.querySelector(".prose .link").click();`);
  assert.deepEqual(await tab.run("return posted.map(({ token, thread, ...rest }) => rest)"), [
    { call: "openPanel", name: "attachment", detail: "12/1" },
  ]);
});

test("edited files outside the worktree open as files instead of empty git changes", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  const artifact = "/home/me/.meh/accounts/antigravity/.gemini/antigravity-cli/brain/s1/native_ui_kit_and_traces.md";
  await tell({ kind: "step", id: "s2", action: "run", subject: "npm test -- login", status: "done" });
  await tell(said("m9", "Done."));
  await tell(finished);
  await tell({ kind: "user_message", id: "u2", device: "desk", content: [{ type: "text", text: "Write the spec" }] });
  await tell({ kind: "turn_started" });
  await tell({
    kind: "step",
    id: "e-out",
    action: "edit",
    subject: artifact,
    status: "done",
    files: [{ path: artifact, added: 167, removed: 0 }],
  });
  await tell(said("m10", `Wrote [native_ui_kit_and_traces.md](file://${artifact}).`));
  await tell(finished);

  assert.equal(
    await tab.run("return [...document.querySelectorAll('.made')].at(-1).innerText.replace(/\\s+/g, ' ')"),
    "native_ui_kit_and_traces.md +167 Open file",
  );
  await tab.run("posted.length = 0; [...document.querySelectorAll('.made button')].at(-1).click()");
  assert.deepEqual(await tab.run("return posted.map(({ token, thread, ...rest }) => rest)"), [
    { call: "openPanel", name: "file", detail: artifact },
  ]);

  await tab.run(`
    const fold = [...document.querySelectorAll(".turn:last-child .fold .act")].at(-1);
    fold.click();
    ${frame}
  `);
  assert.equal(await tab.run("return document.querySelector('.turn:last-child .steps .step-line').getAttribute('aria-expanded')"), null);
  await tab.run(`posted.length = 0; document.querySelector(".turn:last-child .steps .step-line").click(); ${frame}`);
  assert.equal(await tab.run("return document.querySelector('.turn:last-child .output')"), null);
  assert.deepEqual(await tab.run("return posted.map(({ token, thread, ...rest }) => rest)"), [
    { call: "openPanel", name: "file", detail: artifact },
  ]);
});

test("a single-file edit opens changes directly while multi-file and failed edits expand", async () => {
  const { tab } = await host.open("finished");
  await tab.run(`${unfold} ${frame}`);
  const edit = `[...document.querySelectorAll(".steps .step-line")].find((b) => b.textContent.startsWith("Edited"))`;
  assert.equal(await tab.run(`return ${edit}.getAttribute("aria-expanded")`), null);
  assert.equal(await tab.run(`return ${edit}.title`), "src/auth/refresh.rs");
  await tab.run(`posted.length = 0; ${edit}.click(); ${frame}`);
  assert.equal(await tab.run("return document.querySelector('.output')"), null);
  assert.deepEqual(await tab.run("return posted.map(({ token, thread, ...rest }) => rest)"), [
    { call: "openPanel", name: "changes", detail: "src/auth/refresh.rs" },
  ]);
  await tab.run(`posted.length = 0; ${edit}.dispatchEvent(new MouseEvent("click", { bubbles: true, metaKey: true })); ${frame}`);
  assert.deepEqual(await tab.run("return posted.map(({ token, thread, ...rest }) => rest)"), [
    { call: "openPanel", name: "changes", detail: "src/auth/refresh.rs", inTab: true },
  ]);

  const multi = await host.open("question");
  await multi.tab.run(`${unfold} ${frame}`);
  const many = `[...document.querySelectorAll(".steps .step-line")].find((b) => b.textContent.startsWith("Edited 4 files"))`;
  assert.equal(await multi.tab.run(`return ${many}.getAttribute("aria-expanded")`), "false");
  await multi.tab.run(`posted.length = 0; ${many}.click(); ${frame}`);
  assert.equal(await multi.tab.run(`return ${many}.getAttribute("aria-expanded")`), "true");
  assert.equal(await multi.tab.run("return document.querySelectorAll('.output .edited').length"), 4);
  assert.deepEqual(await multi.tab.run("return posted.filter(({ call }) => call === 'openPanel')"), []);

  const failed = await host.open("running");
  const tell = teller(failed.tab, failed.scene);
  await tell({
    kind: "step",
    id: "e-fail",
    action: "edit",
    subject: "src/auth/refresh.rs",
    status: "failed",
    files: [{ path: "src/auth/refresh.rs", added: 0, removed: 0 }],
    result: [{ type: "text", text: "old_string not found" }],
  });
  await failed.tab.run(`${unfold} ${frame}`);
  const bad = `[...document.querySelectorAll(".steps .step-line")].find((b) => b.textContent.includes("refresh.rs"))`;
  assert.equal(await failed.tab.run(`return ${bad}.getAttribute("aria-expanded")`), "false");
  await failed.tab.run(`${bad}.click(); ${frame}`);
  assert.match(await failed.tab.run("return document.querySelector('.output').textContent"), /old_string not found/);
});

test("resource links in step results stay in the drawer, keep widgets reachable, and never open local files", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  const spillPath = "/home/you/.meh/accounts/antigravity/.gemini/antigravity-cli/brain/s1/.system_generated/steps/1/output.txt";
  await tell({
    kind: "step",
    id: "sentry-1",
    action: "other",
    subject: "sentry.search_traces",
    status: "done",
    mcp: { source: { kind: "service", extension: "sentry", installation: "i1" }, tool: "search_traces" },
    result: [{ type: "resource_link", uri: `file://${spillPath}`, name: "mcp_tool_output", mime: "text/plain", bytes: 4096 }],
  });
  await tell({
    kind: "step",
    id: "links-1",
    action: "other",
    subject: "docs.lookup",
    status: "done",
    result: [
      { type: "resource_link", uri: "https://example.com/report.pdf", name: "Load test report" },
      { type: "resource_link", uri: "sentry+https://sentry.io/traces/1", name: "Prefixed trace" },
      { type: "resource_link", uri: "javascript:alert(1)", name: "Bad link" },
      { type: "resource_link", uri: `file://${spillPath}`, name: "" },
    ],
  });
  await tell({
    kind: "step",
    id: "img-only",
    action: "other",
    subject: "take_screenshot",
    status: "done",
    result: [{ type: "image", mime: "image/png", data: { base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=" } }],
  });
  await tab.run(`${unfold} ${frame}`);

  assert.equal(await tab.run("return document.querySelectorAll('.turn:last-child .card-button, .turn:last-child .card').length"), 0);

  const imgLine = `[...document.querySelectorAll(".turn:last-child .steps .step-line")].find((b) => b.textContent.includes("Take screenshot"))`;
  assert.equal(await tab.run(`return ${imgLine}.getAttribute("aria-expanded")`), null);

  const sentryLine = `[...document.querySelectorAll(".turn:last-child .steps .step-line")].find((b) => b.textContent.includes("search traces"))`;
  assert.equal(await tab.run(`return ${sentryLine}.getAttribute("aria-expanded")`), "false");
  await tab.run(`posted.length = 0; ${sentryLine}.click(); ${frame}`);
  const spillOutput = await tab.run<{ text: string; buttons: number; openPanels: number }>(
    "const out = document.querySelector('.turn:last-child .output'); return { text: out?.textContent ?? '', buttons: out?.querySelectorAll('button').length ?? 0, openPanels: posted.filter((m) => m.call === 'openPanel').length };",
  );
  assert.equal(spillOutput.text.trim(), "mcp_tool_output");
  assert.equal(spillOutput.buttons, 0);
  assert.equal(spillOutput.openPanels, 0);
  assert.doesNotMatch(spillOutput.text, /antigravity|output\.txt/);

  const linksLine = `[...document.querySelectorAll(".turn:last-child .steps .step-line")].find((b) => b.textContent.includes("lookup"))`;
  await tab.run(`posted.length = 0; ${linksLine}.click(); ${frame}`);
  const rendered = await tab.run<{ links: string[]; plain: string[] }>(
    `const rows = [...document.querySelectorAll('.turn:last-child .output .step-link')];
     return {
       links: rows.flatMap((row) => [...row.querySelectorAll('button.link')].map((b) => b.textContent)),
       plain: rows.flatMap((row) => [...row.querySelectorAll('code')].map((c) => c.textContent)),
     };`,
  );
  assert.deepEqual(rendered.links, ["Load test report"]);
  assert.deepEqual(rendered.plain, ["mcp_tool_output", "Prefixed trace", "Bad link", "output.txt"]);

  await tab.run(`document.querySelector('.turn:last-child .output .step-link button.link').click(); ${frame}`);
  assert.deepEqual(await tab.run<string[]>("return posted.filter((m) => m.call === 'openLink').map((m) => m.url)"), ["https://example.com/report.pdf"]);

  const resSeq = scene.events.at(-1)!.seq + 4;
  await tell({
    kind: "step",
    id: "mcp-res-1",
    action: "other",
    subject: "notes.lookup",
    status: "done",
    result: [
      { type: "text", text: "Found report." },
      {
        type: "resource_link",
        uri: "notes+doc://report",
        name: "Weekly Report",
        mime: "text/markdown",
        resource: { server: "Notes", leads: "c:1", uri: "doc://report" },
      },
    ],
  });
  await tab.run(`${frame} [...document.querySelectorAll(".turn:last-child .steps .step-line")].find((b) => b.textContent?.toLowerCase().includes("notes")).click(); ${frame}`);
  await tab.run(`posted.length = 0; [...document.querySelectorAll('.turn:last-child .output .step-link button.link')].find((b) => b.textContent === 'Weekly Report').click(); ${frame}`);
  assert.deepEqual(
    await tab.run("return posted.filter((m) => m.call === 'openPanel').map(({ name, detail, inTab }) => ({ name, detail, ...(inTab !== undefined && { inTab }) }))"),
    [{ name: "resource", detail: `${resSeq}/1` }],
  );
  await tab.run(`posted.length = 0; [...document.querySelectorAll('.turn:last-child .output .step-link button.link')].find((b) => b.textContent === 'Weekly Report').dispatchEvent(new MouseEvent('click', { bubbles: true, metaKey: true })); ${frame}`);
  assert.deepEqual(
    await tab.run("return posted.filter((m) => m.call === 'openPanel').map(({ name, detail, inTab }) => ({ name, detail, ...(inTab !== undefined && { inTab }) }))"),
    [{ name: "resource", detail: `${resSeq}/1`, inTab: true }],
  );

  const widgetRun = await host.open("running");
  const tellWidget = teller(widgetRun.tab, widgetRun.scene);
  const seq = widgetRun.scene.events.at(-1)!.seq + 1;
  const widgetStep = {
    kind: "step" as const,
    id: "sentry-w",
    action: "other" as const,
    subject: "sentry.get_trace_details",
    status: "done" as const,
    mcp: { source: { kind: "service" as const, extension: "sentry", installation: "i1" }, tool: "get_trace_details" },
    result: [{ type: "resource_link" as const, uri: `file://${spillPath}`, name: "mcp_tool_output" }],
  };
  await widgetRun.tab.run(`
    window.steps[${seq}] = ${JSON.stringify(widgetStep)};
    window.widgets[${seq}] = { title: "Trace 9f2a", blocks: [{ block: "quiet", text: "From widget" }] };
  `);
  await tellWidget(widgetStep);
  await widgetRun.tab.run(`${unfold} ${frame} [...document.querySelectorAll(".turn:last-child .steps .step-line")].find((b) => b.textContent.includes("trace details")).click(); ${frame}`);
  assert.match(await widgetRun.tab.run<string>("return document.querySelector('.turn:last-child .output .widget')?.innerText ?? ''"), /Trace 9f2a/);

  const mediaWidgetSeq = seq + 1;
  const mediaWidgetStep = {
    kind: "step" as const,
    id: "sentry-img",
    action: "other" as const,
    subject: "sentry.render_chart",
    status: "done" as const,
    mcp: { source: { kind: "service" as const, extension: "sentry", installation: "i1" }, tool: "render_chart" },
    result: [{ type: "image" as const, mime: "image/png", data: { base64: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=" } }],
  };
  await widgetRun.tab.run(`
    window.steps[${mediaWidgetSeq}] = ${JSON.stringify(mediaWidgetStep)};
    window.widgets[${mediaWidgetSeq}] = { title: "Chart widget", blocks: [{ block: "quiet", text: "From media step" }] };
  `);
  await tellWidget(mediaWidgetStep);
  await widgetRun.tab.run(`${frame} [...document.querySelectorAll(".turn:last-child .steps .step-line")].find((b) => b.textContent.includes("render chart")).click(); ${frame}`);
  assert.match(await widgetRun.tab.run<string>("return [...document.querySelectorAll('.turn:last-child .output .widget')].at(-1)?.innerText ?? ''"), /Chart widget/);

  const expired = await host.open("running");
  const tellExpired = teller(expired.tab, expired.scene);
  await tellExpired({
    kind: "step",
    id: "brief-link",
    action: "other",
    subject: "docs.expired",
    status: "done",
    brief: { is_gone: true },
    result: [
      { type: "text", text: "" },
      { type: "resource_link", uri: "https://example.com/kept.pdf", name: "Kept report" },
    ],
  });
  await tellExpired({
    kind: "step",
    id: "offline-link",
    action: "other",
    subject: "docs.offline",
    status: "done",
    brief: {},
    result: [
      { type: "text", text: "" },
      { type: "resource_link", uri: "https://example.com/offline.pdf", name: "Offline report" },
    ],
  });
  await expired.tab.run(`${unfold} ${frame}`);
  await expired.tab.run(`
    [...document.querySelectorAll(".turn:last-child .steps .step-line")]
      .filter((b) => b.textContent.includes("expired") || b.textContent.includes("offline"))
      .forEach((b) => b.click());
    ${frame}
  `);
  const keptLinks = await expired.tab.run<string[]>(
    "return [...document.querySelectorAll('.turn:last-child .output .step-link button.link')].map((b) => b.textContent)",
  );
  assert.deepEqual(keptLinks, ["Kept report", "Offline report"]);
});

test("a video card shows a poster and duration inline, plays inline with a quality picker, and opens in side panel or tab", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  await tell({
    kind: "shown",
    by: "show",
    content: [
      {
        type: "resource",
        uri: "meh://shown/telescope_trailer_30s.mp4",
        mime: "video/mp4",
        data: { blob: { id: "video-trailer", bytes: 32_000_000, text: false } },
      },
    ],
  });
  await tab.run(`
    await new Promise((resolve) => {
      const check = () => {
        const badge = document.querySelector('.video-badge');
        if (badge && !badge.hidden && badge.textContent === '0:30') resolve(null);
        else requestAnimationFrame(check);
      };
      check();
    });
  `);
  const before = await tab.run<{
    name: string;
    duration: string;
    hasPlay: boolean;
    actions: string[];
  }>(`
    const card = document.querySelector('figure.card:has(.video-card)');
    return {
      name: card.querySelector('figcaption .name').textContent,
      duration: card.querySelector('.video-badge').textContent,
      hasPlay: !!card.querySelector('button.video-play'),
      actions: [...card.querySelectorAll('figcaption .actions button')].map((b) => b.getAttribute('aria-label')),
    };
  `);
  assert.equal(before.name, "telescope_trailer_30s.mp4");
  assert.equal(before.duration, "0:30");
  assert.equal(before.hasPlay, true);
  assert.deepEqual(before.actions, [
    "Save telescope_trailer_30s.mp4",
  ]);

  await tab.run(`document.querySelector('figure.card:has(.video-card) button.video-play').click();`);
  await tab.run(`
    await new Promise((resolve) => {
      const check = () => {
        if (document.querySelector('figure.card:has(.video-card) select.video-quality')) resolve(null);
        else requestAnimationFrame(check);
      };
      check();
    });
  `);
  const playing = await tab.run<{ isPlaying: boolean; overlayHidden: boolean; options: string[] }>(`
    const card = document.querySelector('figure.card:has(.video-card)');
    const select = card.querySelector('select.video-quality');
    return {
      isPlaying: card.querySelector('.video-stage').classList.contains('is-playing'),
      overlayHidden: card.querySelector('.video-overlay').hidden,
      options: [...select.options].map((o) => o.value),
    };
  `);
  assert.equal(playing.isPlaying, true);
  assert.equal(playing.overlayHidden, true);
  assert.deepEqual(playing.options, ["auto", "source", "720p", "480p", "360p"]);
});

test("an audio card streams metadata, toggles speed and mute, opens whole, and clears on 410", async () => {
  const { tab, scene } = await host.open("running");
  const tell = teller(tab, scene);
  await tell({
    kind: "shown",
    by: "show",
    content: [
      {
        type: "resource",
        uri: "meh://shown/theme_song.wav",
        mime: "audio/wav",
        data: { blob: { id: "audio-demo-theme", bytes: 24_044, text: false } },
      },
    ],
  });
  await tab.run(`
    await new Promise((resolve) => {
      const check = () => {
        const time = document.querySelector('figure.card:has(.audio-card) .audio-time');
        if (time && time.textContent && time.textContent.includes('/ 0:03')) resolve(null);
        else requestAnimationFrame(check);
      };
      check();
    });
  `);
  const before = await tab.run<{
    name: string;
    time: string;
    rate: string;
    seekDisabled: boolean;
    actions: string[];
  }>(`
    const card = document.querySelector('figure.card:has(.audio-card)');
    return {
      name: card.querySelector('figcaption .name').textContent,
      time: card.querySelector('.audio-time').textContent,
      rate: card.querySelector('.audio-rate').textContent,
      seekDisabled: card.querySelector('.audio-seek').disabled,
      actions: [...card.querySelectorAll('figcaption .actions button')].map((b) => b.getAttribute('aria-label')),
    };
  `);
  assert.equal(before.name, "theme_song.wav");
  assert.equal(before.time, "0:00 / 0:03");
  assert.equal(before.rate, "1×");
  assert.equal(before.seekDisabled, false);
  assert.deepEqual(before.actions, [
    "Save theme_song.wav",
  ]);

  const toggled = await tab.run<{ rate: string; rateLabel: string; muted: boolean; muteLabel: string; seekText: string }>(`
    const card = document.querySelector('figure.card:has(.audio-card)');
    card.querySelector('.audio-rate').click();
    card.querySelector('.audio-mute').click();
    const audio = card.querySelector('audio');
    return {
      rate: card.querySelector('.audio-rate').textContent,
      rateLabel: card.querySelector('.audio-rate').getAttribute('aria-label'),
      muted: audio.muted,
      muteLabel: card.querySelector('.audio-mute').getAttribute('aria-label'),
      seekText: card.querySelector('.audio-seek').getAttribute('aria-valuetext'),
    };
  `);
  assert.equal(toggled.rate, "1.25×");
  assert.equal(toggled.rateLabel, "Playback speed 1.25×");
  assert.equal(toggled.muted, true);
  assert.equal(toggled.muteLabel, "Unmute");
  assert.equal(toggled.seekText, "0:00 of 0:03");

  const pauseClearsLoading = await tab.run<string>(`
    const card = document.querySelector('figure.card:has(.audio-card)');
    const audio = card.querySelector('audio');
    Object.defineProperty(audio, 'paused', { configurable: true, get: () => false });
    audio.dispatchEvent(new Event('waiting'));
    Object.defineProperty(audio, 'paused', { configurable: true, get: () => true });
    audio.dispatchEvent(new Event('pause'));
    delete audio.paused;
    return card.querySelector('.media-line').textContent;
  `);
  assert.equal(pauseClearsLoading, "");

  const bufferedRange = await tab.run<{ left: string; width: string }>(`
    const card = document.querySelector('figure.card:has(.audio-card)');
    const audio = card.querySelector('audio');
    Object.defineProperty(audio, 'buffered', {
      configurable: true,
      get: () => ({ length: 1, start: () => 1.5, end: () => 3.0 }),
    });
    audio.dispatchEvent(new Event('progress'));
    delete audio.buffered;
    const bar = card.querySelector('.audio-buffered');
    return { left: bar.style.left, width: bar.style.width };
  `);
  assert.equal(Number.parseFloat(bufferedRange.left), 50);
  assert.equal(Number.parseFloat(bufferedRange.width), 50);

  const retryPreservesRate = await tab.run<number>(`
    const card = document.querySelector('figure.card:has(.audio-card)');
    const audio = card.querySelector('audio');
    audio.currentTime = 1.5;
    audio.dispatchEvent(new Event('error'));
    await new Promise((resolve) => {
      const check = () => {
        const btn = card.querySelector('.media-line button.link');
        if (btn) resolve(null);
        else requestAnimationFrame(check);
      };
      check();
    });
    card.querySelector('.media-line button.link').click();
    await new Promise((resolve) => {
      const check = () => {
        if (audio.readyState >= 1) resolve(null);
        else requestAnimationFrame(check);
      };
      check();
    });
    return audio.playbackRate;
  `);
  assert.equal(retryPreservesRate, 1.25);

  await tab.run(`meh.hear({ tell: "only", thread: ${JSON.stringify(scene.thread)}, at: { seq: 1, index: 0 }, block: { type: "resource", uri: "meh://shown/theme_song.wav", mime: "audio/wav", data: { blob: { id: "audio-demo-theme", bytes: 4800000, text: false } } } })`);
  await tab.run(`
    await new Promise((resolve) => {
      const check = () => {
        if (document.querySelector('.whole-audio .audio-name')) resolve(null);
        else requestAnimationFrame(check);
      };
      check();
    });
  `);
  const panel = await tab.run<{ name: string; sub: string }>(`
    return {
      name: document.querySelector('.whole-audio .audio-name').textContent,
      sub: document.querySelector('.whole-audio .audio-sub').textContent,
    };
  `);
  assert.equal(panel.name, "theme_song.wav");
  assert.equal(panel.sub, "WAV · 4.8 MB");

  const { tab: clearedTab, scene: clearedScene } = await host.open("running");
  await teller(clearedTab, clearedScene)({
    kind: "shown",
    by: "show",
    content: [
      {
        type: "audio",
        mime: "audio/wav",
        data: { blob: { id: "cleared-audio", bytes: 24_044, text: false } },
      },
    ],
  });
  await clearedTab.run(`
    await new Promise((resolve) => {
      const check = () => {
        if (document.querySelector('p.gone')) resolve(null);
        else requestAnimationFrame(check);
      };
      check();
    });
  `);
  const goneText = await clearedTab.run<string>(`return document.querySelector('p.gone').textContent`);
  assert.equal(goneText, "Audio expired");

  await clearedTab.run(`meh.hear({ tell: "only", thread: ${JSON.stringify(clearedScene.thread)}, at: { seq: 1, index: 0 }, block: { type: "audio", mime: "audio/wav", data: { blob: { id: "cleared-audio-panel", bytes: 24044, text: false } } } })`);
  await clearedTab.run(`
    await new Promise((resolve) => {
      const check = () => {
        if (document.querySelector('.whole-audio p.gone')) resolve(null);
        else requestAnimationFrame(check);
      };
      check();
    });
  `);
  const panelGone = await clearedTab.run<string>(`return document.querySelector('.whole-audio p.gone').textContent`);
  assert.equal(panelGone, "Audio expired");
  assert.deepEqual(clearedTab.errors, []);
  await clearedTab.close();
});

test("artifact cards collapse per turn, omit opened cards, clamp long notes, and open beside or expanded", async () => {
  const { tab, scene } = await host.open("artifacts", { width: 760, height: 900 });
  const readCards = () =>
    tab.run<{ name: string; detail: string; title: string }[]>(
      `return [...document.querySelectorAll('.artifact-card')].map((card) => ({
        name: card.querySelector('.name').textContent,
        detail: card.querySelector('.by').textContent,
        title: card.title,
      }))`,
    );

  const expected = [
    {
      name: "Wide-Event Store for Agents (Proposal v13)",
      detail: "Created · Space Artifact · v3",
      title: "Wide-Event Store for Agents (Proposal v13)\nCreated · Space Artifact · v3",
    },
    {
      name: "Wide-Event Store for Agents (Proposal v13)",
      detail: "Updated · v5 · Upgrade to presentation-ready illustrated narrative covering architecture, SVG diagrams, scale distributions, interactive economics, competitive landscape, trade-offs, and validation gate across desktop and narrow viewports",
      title: "Wide-Event Store for Agents (Proposal v13)\nUpdated · v5 · Upgrade to presentation-ready illustrated narrative covering architecture, SVG diagrams, scale distributions, interactive economics, competitive landscape, trade-offs, and validation gate across desktop and narrow viewports",
    },
    {
      name: "Wide-Event Store Production Rollout, Backfill Verification, and Canary Cutover Checklist",
      detail: "Created · Project Artifact · v1",
      title: "Wide-Event Store Production Rollout, Backfill Verification, and Canary Cutover Checklist\nCreated · Project Artifact · v1",
    },
  ];
  assert.deepEqual(await readCards(), expected);

  await tab.run(`meh.hear({ tell: "viewMode", view: "summary" }); ${frame}`);
  assert.deepEqual(await readCards(), expected);
  await tab.run(`meh.hear({ tell: "viewMode", view: "transcript" }); ${frame}`);

  const heights = await tab.run<{ longNoteHeight: number; longTitleHeight: number; overflow: number }>(
    `const cards = [...document.querySelectorAll('.artifact-card')];
     return {
       longNoteHeight: cards[1].querySelector('.by').getBoundingClientRect().height,
       longTitleHeight: cards[2].querySelector('.name').getBoundingClientRect().height,
       overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
     };`,
  );
  assert.ok(heights.longNoteHeight <= 37, `expected 2-line clamp <= 36px, got ${heights.longNoteHeight}`);
  assert.ok(heights.longTitleHeight <= 21, `expected 1-line title <= 20px, got ${heights.longTitleHeight}`);
  assert.equal(heights.overflow, 0);

  await tab.run(`document.querySelectorAll('.artifact-card')[0].click()`);
  await tab.run(`document.querySelectorAll('.artifact-card')[2].dispatchEvent(new MouseEvent('click', { bubbles: true, ctrlKey: true }))`);
  const opened = (await calls(tab))
    .filter((call): call is Extract<typeof call, { call: "openPanel" }> => call.call === "openPanel")
    .map(({ name, detail, inTab }) => ({ name, detail, ...(inTab && { inTab }) }));
  assert.deepEqual(opened, [
    { name: "artifact", detail: "01ARTPROPOSAL0000000000001" },
    { name: "artifact", detail: "01ARTCHECKLIST000000000002", inTab: true },
  ]);

  const tell = teller(tab, scene);
  await tell({ kind: "user_message", id: "live-u", device: "desk", content: [{ type: "text", text: "Build a dashboard" }], queued: false });
  await tell({ kind: "turn_started" });
  await tell({
    kind: "shown",
    by: "artifact",
    content: [{ type: "resource_link", uri: "meh://artifact/01ARTLIVE00000000000000003", name: "Live Metrics", mime: "Created · Artifact · v1" }],
  });
  await tab.run(`window.__liveCard = document.querySelectorAll('.artifact-card')[3]`);
  await tell({
    kind: "shown",
    by: "artifact",
    content: [{ type: "resource_link", uri: "meh://artifact/01ARTLIVE00000000000000003", name: "Live Metrics v2", mime: "Updated · v2 · Add p99 latency" }],
  });
  await tell({
    kind: "shown",
    by: "artifact",
    content: [{ type: "resource_link", uri: "meh://artifact/01ARTLIVE00000000000000003", name: "Live Metrics v2", mime: "Opened · Artifact · v2" }],
  });
  const liveCheck = await tab.run<{ count: number; sameNode: boolean; name: string; detail: string }>(
    `const cards = [...document.querySelectorAll('.artifact-card')];
     const live = cards[3];
     return {
       count: cards.length,
       sameNode: live === window.__liveCard,
       name: live.querySelector('.name').textContent,
       detail: live.querySelector('.by').textContent,
     };`,
  );
  assert.deepEqual(liveCheck, {
    count: 4,
    sameNode: true,
    name: "Live Metrics v2",
    detail: "Created · Artifact · v2",
  });

  await tab.run(
    `meh.hear({ tell: "names", names: { devices: {}, profiles: {}, models: {}, artifacts: { "01ARTLIVE00000000000000003": "Live Metrics Renamed" } } }); ${frame}`,
  );
  const renamedCheck = await tab.run<{ sameNode: boolean; name: string; title: string }>(
    `const cards = [...document.querySelectorAll('.artifact-card')];
     const live = cards[3];
     return {
       sameNode: live === window.__liveCard,
       name: live.querySelector('.name')?.textContent ?? '',
       title: live.title,
     };`,
  );
  assert.deepEqual(renamedCheck, {
    sameNode: true,
    name: "Live Metrics Renamed",
    title: "Live Metrics Renamed\nCreated · Artifact · v2",
  });

  await tab.size(280, 900);
  await tab.run(frame);
  const mobileOverflow = await tab.run<number>(`return document.documentElement.scrollWidth - document.documentElement.clientWidth`);
  assert.equal(mobileOverflow, 0);

  assert.deepEqual(tab.errors, []);
  await tab.close();

  const { tab: mobile } = await host.open("artifacts", { width: 280, height: 900, platform: "mobile" });
  const mobileCards = await mobile.run<{ isButton: boolean; title: string; overflow: number }>(
    `const cards = [...document.querySelectorAll('.artifact-card')];
     return {
       isButton: cards.every((card) => card.tagName === 'BUTTON'),
       title: cards[0].title,
       overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
     };`,
  );
  assert.deepEqual(mobileCards, {
    isButton: true,
    title: "Wide-Event Store for Agents (Proposal v13)\nCreated · Space Artifact · v3",
    overflow: 0,
  });
  await mobile.run(`document.querySelectorAll('.artifact-card')[0].click()`);
  const mobileOpened = (await calls(mobile))
    .filter((call): call is Extract<typeof call, { call: "openPanel" }> => call.call === "openPanel")
    .map(({ name, detail, inTab }) => ({ name, detail, ...(inTab && { inTab }) }));
  assert.deepEqual(mobileOpened, [{ name: "artifact", detail: "01ARTPROPOSAL0000000000001" }]);
  assert.deepEqual(mobile.errors, []);
  await mobile.close();
});
