import assert from "node:assert/strict";
import { test } from "node:test";
import { NOW, calls, frame, hostForTests, teller } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

test("an answer that looks like a secret warns in a tab", async () => {
  const { tab } = await host.open("question", { width: 900, height: 600 });
  await tab.run(`meh.hear({ tell: "strip", on: true }); ${frame}`);

  const initial = await tab.run<{ display: string; questionShown: boolean; heights: number[] }>(
    `return {
      display: getComputedStyle(document.querySelector(".scroll")).display,
      questionShown: !!document.querySelector(".strip .question") && !document.querySelector(".strip").hidden,
      heights: posted.filter((m) => m.call === "strip").map((m) => m.height),
    }`,
  );
  assert.equal(initial.display, "none");
  assert.equal(initial.questionShown, true);
  const baseHeight = initial.heights.at(-1) ?? 0;
  assert.ok(baseHeight > 40, `expected positive strip height, got ${baseHeight}`);

  await tab.run(`meh.hear({ tell: "reply", text: "sk-ant-api03-1234567890abcdef1234567890" }); ${frame}`);
  const warned = await tab.run<{ warningVisible: boolean; text: string; height: number }>(
    `const warning = document.querySelector(".strip .question .warning");
     return {
       warningVisible: !!warning && !warning.hidden,
       text: warning?.textContent ?? "",
       height: posted.filter((m) => m.call === "strip").at(-1)?.height ?? 0,
     }`,
  );
  assert.equal(warned.warningVisible, true);
  assert.match(warned.text, /password or a key/);
  assert.match(warned.text, /Send it anyway/);
  assert.match(warned.text, /Don't send it/);
  assert.ok(warned.height > baseHeight, `expected strip to grow for warning (${warned.height} > ${baseHeight})`);

  const heardWhileWarned = await calls(tab);
  assert.equal(heardWhileWarned.some((m) => m.call === "answer"), false);
  assert.equal(heardWhileWarned.some((m) => m.call === "closable" && m.on === true), true);

  await tab.run(`meh.hear({ tell: "dismiss" }); ${frame}`);
  const dismissed = await tab.run<{ warningHidden: boolean; height: number }>(
    `const warning = document.querySelector(".strip .question .warning");
     return {
       warningHidden: !warning || warning.hidden,
       height: posted.filter((m) => m.call === "strip").at(-1)?.height ?? 0,
     }`,
  );
  assert.equal(dismissed.warningHidden, true);
  assert.ok(dismissed.height <= baseHeight + 2, `expected strip to shrink back (${dismissed.height} <= ${baseHeight})`);
  assert.equal((await calls(tab)).some((m) => m.call === "answer"), false);

  await tab.run(`meh.hear({ tell: "reply", text: "1" }); ${frame}`);
  assert.equal((await calls(tab)).some((m) => m.call === "answer"), true);
  assert.deepEqual(tab.errors, []);
});

test("a secret request shows in a tab and sends the secret", async () => {
  const { tab, scene } = await host.open("running", { width: 900, height: 600 });
  const push = teller(tab, scene);
  await tab.run(`meh.hear({ tell: "strip", on: true }); ${frame}`);
  assert.equal(await tab.run("return posted.filter((m) => m.call === 'strip').at(-1)?.height"), 0);

  await push({ kind: "secret_asked", id: "sec-1", name: "STRIPE_KEY", why: "Run billing tests", minutes: 5 });
  const shown = await tab.run<{ visible: boolean; headline: string; height: number }>(
    `const card = document.querySelector(".strip .question.secret");
     return {
       visible: !!card && !document.querySelector(".strip").hidden,
       headline: card?.querySelector(".headline")?.textContent ?? "",
       height: posted.filter((m) => m.call === "strip").at(-1)?.height ?? 0,
     }`,
  );
  assert.equal(shown.visible, true);
  assert.match(shown.headline, /STRIPE_KEY/);
  assert.ok(shown.height > 60, `expected secret card height > 60, got ${shown.height}`);

  await tab.run(`const input = document.querySelector(".strip .secret input");
    input.value = "sk_test_123456";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    document.querySelector(".strip .secret .button.main").click();
    ${frame}`);
  const gave = (await calls(tab)).find((m) => m.call === "giveSecret");
  assert.deepEqual(gave && { request: gave.request, value: gave.value }, { request: "sec-1", value: "sk_test_123456" });
  assert.deepEqual(tab.errors, []);
});

test("going back from a tab keeps the conversation scroll position", async () => {
  const { tab, scene } = await host.open("long", { width: 900, height: 600 });
  const push = teller(tab, scene);
  await tab.run(`const box = document.querySelector(".scroll"); box.scrollTop = Math.round(box.scrollHeight / 3); ${frame}`);
  const before = await tab.run<{ scrollTop: number; key: string; top: number }>(
    `const box = document.querySelector(".scroll");
     const boxTop = box.getBoundingClientRect().top;
     const node = [...document.querySelectorAll("[data-key]")].find((n) => n.getBoundingClientRect().bottom > boxTop + 10);
     return { scrollTop: box.scrollTop, key: node.dataset.key, top: Math.round(node.getBoundingClientRect().top - boxTop) };`,
  );
  assert.ok(before.scrollTop > 100, `expected scrolled up, got ${before.scrollTop}`);

  await tab.run(`meh.hear({ tell: "strip", on: true }); ${frame}`);
  await push({ kind: "asked", id: "q-scroll", question: "Pick `one`?", choices: ["First", "Second"], pick: 0 });
  const qHeight = await tab.run<number>("return posted.filter((m) => m.call === 'strip').at(-1)?.height ?? 0");
  assert.ok(qHeight > 40);
  await tab.size(900, qHeight);
  await tab.run(`meh.hear({ tell: "reply", text: "sk-ant-api03-1234567890abcdef1234567890" }); ${frame}`);
  const warnHeight = await tab.run<number>("return posted.filter((m) => m.call === 'strip').at(-1)?.height ?? 0");
  assert.ok(warnHeight > qHeight);
  await tab.size(900, warnHeight);
  assert.equal(await tab.run("return document.querySelector('.scroll').clientHeight"), 0);

  await tab.run(`meh.hear({ tell: "dismiss" }); ${frame}`);
  await push({ kind: "question_withdrawn", id: "q-scroll", question: "Pick `one`?", dismissed: true });
  assert.equal(await tab.run("return posted.filter((m) => m.call === 'strip').at(-1)?.height"), 0);

  await tab.size(900, 600);
  await tab.run(`meh.hear({ tell: "strip", on: false }); ${frame}`);
  const after = await tab.run<{ scrollTop: number; top: number }>(
    `const box = document.querySelector(".scroll");
     const boxTop = box.getBoundingClientRect().top;
     const node = document.querySelector(\`[data-key="\${${JSON.stringify(before.key)}}"]\`);
     return { scrollTop: box.scrollTop, top: Math.round(node.getBoundingClientRect().top - boxTop) };`,
  );
  assert.ok(Math.abs(after.scrollTop - before.scrollTop) <= 4, `scrollTop drifted: ${before.scrollTop} -> ${after.scrollTop}`);
  assert.ok(Math.abs(after.top - before.top) <= 4, `anchor top drifted: ${before.top} -> ${after.top}`);
  assert.deepEqual(tab.errors, []);
});

test("reloading the same thread in strip mode re-reports strip height", async () => {
  const { tab, scene } = await host.open("question", { width: 900, height: 600 });
  await tab.run(`meh.hear({ tell: "strip", on: true }); ${frame}`);
  const beforeCount = await tab.run<number>("return posted.filter((m) => m.call === 'strip').length");
  assert.ok(beforeCount >= 1);

  await tab.run(
    `meh.hear({ tell: "load", thread: ${JSON.stringify(scene.thread)}, summary: ${JSON.stringify(scene.summary)}, events: ${JSON.stringify(scene.events)}, place: null, sending: [], picturesHere: [] }); ${frame}`,
  );
  const strips = await tab.run<number[]>("return posted.filter((m) => m.call === 'strip').map((m) => m.height)");
  assert.ok(strips.length > beforeCount, "expected reload to re-report strip height");
  assert.ok((strips.at(-1) ?? 0) > 40);
  assert.deepEqual(tab.errors, []);
});

test("leaving strip mode flushes a pending hidden draw", async () => {
  const { tab, scene } = await host.open("running", { width: 900, height: 600 });
  await tab.run(`meh.hear({ tell: "strip", on: true }); ${frame}`);
  const event = {
    seq: scene.events.length + 1,
    at_ms: NOW,
    kind: "asked",
    id: "q-hidden",
    question: "Did it flush?",
    choices: ["Yes"],
    pick: 0,
  };
  const summary = { ...scene.summary, seq: event.seq };
  await tab.run(
    `Object.defineProperty(document, "hidden", { configurable: true, get: () => true });
     meh.hear({ tell: "append", event: ${JSON.stringify(event)}, summary: ${JSON.stringify(summary)} });
     meh.hear({ tell: "strip", on: false });
     Object.defineProperty(document, "hidden", { configurable: true, get: () => false });
     ${frame}`,
  );
  const shown = await tab.run<boolean>("return !!document.querySelector('.log .question') && document.body.textContent.includes('Did it flush?')");
  assert.equal(shown, true);
  assert.deepEqual(tab.errors, []);
});

test("a secret warning in a short capped strip scrolls into view", async () => {
  const { tab, scene } = await host.open("running", { width: 900, height: 600 });
  const push = teller(tab, scene);
  await tab.run(`meh.hear({ tell: "strip", on: true }); ${frame}`);
  await push({
    kind: "asked",
    id: "q-tall",
    question: "Which option should I pick?\n\n- Option one\n- Option two\n- Option three",
    choices: ["First choice", "Second choice", "Third choice", "Fourth choice", "Fifth choice"],
    pick: 0,
  });
  await tab.size(900, 180);
  await tab.run(`meh.hear({ tell: "reply", text: "sk-ant-api03-1234567890abcdef1234567890" }); ${frame}`);
  const rect = await tab.run<{ bottom: number; innerHeight: number }>(
    `const w = document.querySelector(".strip .question .warning");
     return { bottom: Math.round(w.getBoundingClientRect().bottom), innerHeight: window.innerHeight };`,
  );
  assert.ok(rect.bottom <= rect.innerHeight + 2, `warning below viewport: ${rect.bottom} > ${rect.innerHeight}`);
  assert.deepEqual(tab.errors, []);
});

test("switching to a tab right after scrolling keeps the real saved place", async () => {
  const { tab } = await host.open("long", { width: 900, height: 600 });
  await tab.run(`const box = document.querySelector(".scroll");
    box.scrollTop = Math.round(box.scrollHeight / 3) + 17;
    box.dispatchEvent(new Event("scroll"));
    meh.hear({ tell: "strip", on: true });
    ${atRest}`);
  const places = await tab.run<{ place: { key: string; offset: number } | null }[]>(
    `return posted.filter((m) => m.call === "place")`,
  );
  assert.ok(places.length >= 1, "expected place to be saved before entering strip");
  const last = places.at(-1)!.place;
  assert.ok(last !== null && last.offset !== 0, `expected non-zero saved offset, got ${JSON.stringify(last)}`);
  assert.deepEqual(tab.errors, []);
});

test("phones do not get the strip container in their DOM", async () => {
  const { tab } = await host.open("question", { width: 390, height: 844, platform: "mobile" });
  assert.equal(await tab.run("return document.querySelector('.strip')"), null);
  assert.deepEqual(tab.errors, []);
});

test("the strip has nothing to scroll at the height it asks for", async () => {
  const { tab } = await host.open("question", { width: 900, height: 600 });
  await tab.run(`meh.hear({ tell: "strip", on: true }); ${frame}`);
  const height = await tab.run<number>("return posted.filter((m) => m.call === 'strip').at(-1).height");
  await tab.size(900, height);
  await tab.run(frame);
  const over = await tab.run<number>("return document.documentElement.scrollHeight - innerHeight");
  assert.equal(over, 0);
  assert.deepEqual(tab.errors, []);
});
