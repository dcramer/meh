import assert from "node:assert/strict";
import { test } from "node:test";
import { looks } from "../../dev/looks.ts";
import { type Scene } from "../../dev/scenes.ts";
import type { Event } from "../../src/proto.ts";
import { type Tab } from "./chrome.ts";
import { HURRIES, NOW, TOKEN, calls, frame, hostForTests } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

const text = (selector: string) => `return document.querySelector(${JSON.stringify(selector)})?.textContent`;
const append = (tab: Tab, event: object, summary: object) => tab.run(`meh.hear({ tell: "append", event: ${JSON.stringify(event)}, summary: ${JSON.stringify(summary)} })`);
const seqOf = (scene: Scene, is: (event: Event) => boolean) => scene.events.findLast(is)!.seq;

test("the page asks the network for nothing but itself", async () => {
  const { tab, server } = await host.open("question");
  await tab.run(atRest);
  assert.deepEqual(tab.requests.filter((url) => !url.startsWith("data:")), [`${server.url}conversation.html`]);
  assert.equal(await tab.run(`return document.fonts.check('600 15px "Geist"') && document.fonts.check('13px "Geist Mono"')`), true);
  assert.deepEqual(tab.errors, []);
});

test("a number shows what Enter sends, and the answer is your message when the log has it", async () => {
  const { tab, scene } = await host.open("question");
  const chosen = () => tab.run<string[]>("return [...document.querySelectorAll('.option')].filter((o) => o.innerText.includes('Enter sends this')).map((o) => o.querySelector('kbd').innerText)");
  await tab.key("2");
  assert.deepEqual((await calls(tab)).map(({ call }) => call).filter((call) => call === "answer" || call === "key"), ["key"]);
  await tab.run("meh.hear({ tell: 'choose', number: 2 })");
  assert.deepEqual(await chosen(), ["2"]);
  await tab.run("meh.hear({ tell: 'choose', number: null })");
  assert.deepEqual(await chosen(), []);
  await tab.run("meh.hear({ tell: 'choose', number: 2 }); meh.hear({ tell: 'reply', text: '2' })");
  const answers = (await calls(tab)).filter((call) => call.call === "answer");
  assert.deepEqual(answers, [{ token: TOKEN, thread: scene.thread, call: "answer", question: "q1", text: "Keep the macros on 0.8 for now", typed: "2" }]);
  const says = () => tab.run<string>("return document.querySelector('.question').innerText");
  assert.doesNotMatch(await says(), /Sending/, "the app says when it goes");
  const sending = (answer: object | null) => tab.run(`meh.hear({ tell: "answering", answer: ${JSON.stringify(answer)} })`);
  await sending({ question: "q1", text: "Keep the macros on 0.8 for now" });
  assert.match(await says(), /Sending your answer\./);
  await sending({ question: "q1", text: "Keep the macros on 0.8 for now", waits: "Waiting for atlas" });
  assert.match(await says(), /Waiting for atlas\./);
  assert.doesNotMatch(await says(), /Sending/);
  assert.deepEqual(await chosen(), []);
  await sending(null);
  assert.equal(await tab.run("return document.querySelectorAll('.option:disabled').length"), 0);
  await sending({ question: "another", text: "No" });
  assert.doesNotMatch(await says(), /Sending/);
  await sending({ question: "q1", text: "Keep the macros on 0.8 for now" });
  const seq = scene.events.length + 1;
  await append(tab, { seq, at_ms: NOW, kind: "answered", id: "q1", answer: "Keep the macros on 0.8 for now", device: "01JDEVICE00000000000000001" }, { ...scene.summary, seq });
  await tab.until("return !document.querySelector('.question')");
  assert.equal(await tab.run(text(".you:has(.asked) .words")), "Keep the macros on 0.8 for now");
  assert.equal(await tab.run(text(".you > .what > .asked")), "How should I handle it? Show all");
  await tab.run("document.querySelector('.asked button').click()");
  assert.equal(await tab.run(text(".you > .what > .asked")), "sqlx 0.9 removes the offline mode your CI uses (SQLX_OFFLINE in ci.yml). How should I handle it?");
  await tab.rightClick(".you:has(.asked) .words");
  assert.match(await tab.run(text(".menu .when")), /\d:\d\d.*, from your phone$/);
});

test("a dismissed question leaves a line at once, which opens the whole question", async () => {
  const { tab, scene } = await host.open("question");
  await tab.run("document.querySelector('.question [title=Dismiss]').click()");
  const dismissals = (await calls(tab)).filter((call) => call.call === "dismissQuestion");
  assert.deepEqual(dismissals, [{ token: TOKEN, thread: scene.thread, call: "dismissQuestion", question: "q1" }]);
  const nothing = (asks_nothing: boolean) => tab.run(`meh.hear({ tell: "summary", summary: ${JSON.stringify({ ...scene.summary, asks_nothing })} }); ${frame}`);
  const isAsked = () => tab.run<boolean>("return document.querySelector('.question') !== null");
  await nothing(true);
  assert.equal(await isAsked(), false);
  assert.equal(await tab.run(text(".line .act[aria-expanded]")), "You dismissed “How should I handle it?”");
  await nothing(false);
  assert.equal(await isAsked(), true, "it was refused");
  const seq = scene.events.length + 1;
  await append(tab, { seq, at_ms: NOW, kind: "question_withdrawn", id: "q1", question: "", dismissed: true }, { ...scene.summary, seq, asks_nothing: true });
  await tab.until("return !document.querySelector('.question')");
  await tab.run("document.querySelector('.line .act[aria-expanded]').click()");
  assert.equal(await tab.run("return document.querySelector('.whole-question').checkVisibility()"), true);
  assert.match((await tab.run<string>(text(".whole-question")))!, /^sqlx 0\.9 removes.*Keep the macros on 0\.8 for now/s);
});

test("an answer that looks like a key is held until you say so", async () => {
  const { tab } = await host.open("question");
  const answers = async () => (await calls(tab)).filter((call) => call.call === "answer").length;
  await tab.run(`meh.hear({ tell: "reply", text: "the password is hunter2" })`);
  assert.equal(await answers(), 0);
  assert.equal(await tab.run("return document.querySelector('.warning').hidden"), false);
  await tab.run("document.querySelector('.warning .main').click()");
  assert.equal(await answers(), 0);
  await tab.run(`meh.hear({ tell: "reply", text: "the password is hunter2" }); document.querySelector('.warning .button:not(.main)').click()`);
  assert.equal(await answers(), 1);
});

const KEY = "not-a-real-key-0000";
const computer = (isOffline: boolean) => `meh.hear({ tell: "computer", name: "atlas", isOffline: ${isOffline} });`;
const types = (value: string) => `const typed = document.querySelector(".secret input"); typed.value = ${JSON.stringify(value)}; typed.dispatchEvent(new Event("input"));`;
const givenBy = async (tab: Tab) => (await calls(tab)).flatMap((call) => (call.call === "giveSecret" ? [call] : []));
const secretTold = (error: string | null) => `meh.hear({ tell: "secretTold", request: "k1", error: ${JSON.stringify(error)} });`;

test("a key goes to the app once, and nothing on the card moves meanwhile", async () => {
  const { tab, scene } = await host.open("needsKey");
  const looks = () => tab.run<string>(`${atRest} return JSON.stringify([".secret", ".secret .field", ".secret .foot .button", ".secret .main"].map((one) => { const { x, y, width, height } = document.querySelector(one).getBoundingClientRect(); return [x, y, width, height]; }))`);
  const says = () => tab.run<string>("return document.querySelector('.secret .note').textContent");
  await tab.run(computer(false));
  assert.equal(await says(), "Kept on atlas for 1 hour, for this thread only.");
  assert.equal(await tab.run("return document.querySelector('.secret .main').disabled"), true);
  const before = await looks();
  await tab.run(types(` ${KEY}\t`));
  assert.equal(await looks(), before);
  assert.doesNotMatch(await tab.run<string>("return document.body.innerText"), new RegExp(KEY));
  await tab.run(`${computer(true)}`);
  assert.deepEqual([await says(), await looks()], ["atlas is offline.", before]);
  await tab.run("document.querySelector('.secret .main').click()");
  assert.deepEqual(await givenBy(tab), []);
  await tab.run(`${computer(false)} document.querySelector(".secret .main").click(); document.querySelector(".secret .main").click()`);
  assert.deepEqual(await givenBy(tab), [{ token: TOKEN, thread: scene.thread, call: "giveSecret", request: "k1", value: KEY }]);
  assert.equal(await looks(), before);
  await tab.run(secretTold("can't reach atlas"));
  assert.deepEqual([await says(), await looks()], ["That didn't work: can't reach atlas.", before]);
  assert.equal(await tab.run("return document.querySelector('.secret input').value.trim()"), KEY);
  await tab.run("document.querySelector('.secret .button:not(.main)').click()");
  assert.equal((await givenBy(tab)).at(-1)!.value, null);
});

test("a key with several lines keeps them", async () => {
  const { tab } = await host.open("needsKey");
  const lines = "-----BEGIN KEY-----\n  abc\n\ndef\n-----END KEY-----";
  await tab.run(`const pasted = new DataTransfer(); pasted.setData("text/plain", ${JSON.stringify(`${lines}\n`)}); document.querySelector(".secret input").dispatchEvent(new ClipboardEvent("paste", { clipboardData: pasted, bubbles: true, cancelable: true }));`);
  const toggle = 'document.querySelector(".secret .icon-button").click();';
  const preview = () => tab.run('return document.querySelector(".secret textarea").value');
  assert.equal(await tab.run('return document.querySelector(".secret .line-count").innerText'), "5 lines");
  assert.equal(await preview(), "");
  await tab.run(toggle);
  assert.equal(await preview(), lines);
  assert.equal(await tab.run('return document.querySelector(".secret textarea").hidden'), false);
  await tab.run(toggle);
  assert.equal(await preview(), "");
  await tab.run(toggle + computer(true));
  assert.equal(await preview(), "");
  await tab.run(computer(false) + toggle + 'document.querySelector(".secret .main").click()');
  assert.equal(await preview(), "");
  assert.equal((await givenBy(tab))[0]!.value, lines);
});

test("a shown key keeps focus for replacement and Enter, then masks in place", async () => {
  const { tab } = await host.open("needsKey");
  await tab.run(`${types(KEY)} document.querySelector(".secret .icon-button").click(); typed.focus();`);
  const paste = (value: string) => tab.run(`
    const pasted = new DataTransfer();
    pasted.setData("text/plain", ${JSON.stringify(value)});
    document.activeElement.dispatchEvent(new ClipboardEvent("paste", { clipboardData: pasted, cancelable: true }));
    return document.activeElement.value;
  `);
  assert.equal(await paste("one\ntwo"), "one\ntwo");
  assert.equal(await paste(KEY), KEY);
  assert.equal(await paste("three\nfour"), "three\nfour");
  const height = () => tab.run('return document.querySelector(".secret .field").offsetHeight');
  const before = await height();
  await tab.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", windowsVirtualKeyCode: 13 });
  assert.equal((await givenBy(tab))[0]!.value, "three\nfour");
  assert.equal(await height(), before);
  await tab.run(secretTold("offline"));
  assert.equal(await height(), before);
});

test("changing a key with several lines starts it over, so none are lost unseen", async () => {
  const { tab } = await host.open("needsKey");
  const typed = 'document.querySelector(".secret input")';
  const paste = `const pasted = new DataTransfer(); pasted.setData("text/plain", "one\\ntwo"); ${typed}.dispatchEvent(new ClipboardEvent("paste", { clipboardData: pasted, bubbles: true, cancelable: true }));`;
  const after = async (key: { key: string; text?: string; windowsVirtualKeyCode: number }) => {
    await tab.run(`${paste} ${typed}.focus()`);
    await tab.send("Input.dispatchKeyEvent", { type: "keyDown", ...key });
    await tab.send("Input.dispatchKeyEvent", { type: "keyUp", ...key });
    return tab.run(`return ${typed}.value`);
  };
  assert.equal(await after({ key: "x", text: "x", windowsVirtualKeyCode: 88 }), "x");
  assert.equal(await after({ key: "Backspace", windowsVirtualKeyCode: 8 }), "");
  assert.equal(await tab.run('return document.querySelector(".secret .main").disabled'), true);
});

test("a key you gave is a line that opens to where it is, until it's gone", async () => {
  const opened = async (name: string) => {
    const { tab } = await host.open(name);
    await tab.run(`${computer(false)} document.querySelector(".line .act[aria-expanded]").click()`);
    return tab.run<string>("return document.querySelector('.line:has(.kept)').innerText");
  };
  assert.match(await opened("keyGiven"), /You gave Claude\s+STRIPE_TEST_KEY[^]*sandbox[^]*\/secrets\/STRIPE_TEST_KEY[^]*On atlas until .* Given at .*, from your phone\./);
  const expired = await opened("keyExpired");
  assert.match(expired, /Expired at/);
  assert.doesNotMatch(expired, /\/secrets\//);
  const archived = await opened("keyArchived");
  assert.match(archived, /Deleted when this thread was archived\./);
  assert.doesNotMatch(archived, /\/secrets\//);
  assert.match(await opened("keyDeclined"), /You didn't give Claude/);
});

test("the app hears when a thread is on screen, and how long its script took", async () => {
  const { tab } = await host.open("finished");
  const { script } = await tab.until<any>("return posted.find((m) => m.call === 'drawn')");
  assert.ok(script > 0, `${script}`);
});

test("a gap asks for what's missing and shows nothing past it until then", async () => {
  const { tab, scene } = await host.open("finished");
  const note = (seq: number) => ({ seq, at_ms: NOW, kind: "note", text: `note ${seq}` });
  const last = scene.events.length;
  const summary = { ...scene.summary, seq: last + 3 };
  await append(tab, note(last + 3), summary);
  await tab.until(`return posted.some((m) => m.call === "needEvents" && m.after === ${last})`);
  assert.doesNotMatch(await tab.run(text("main")), /note \d/);
  assert.match(await tab.run("return document.querySelector('main').innerText"), /Catching up\./);
  await append(tab, note(last + 1), summary);
  await append(tab, note(last + 2), summary);
  await tab.until(`return document.querySelector('main').innerText.includes("note ${last + 3}")`);
  const shown = (await tab.run<string>("return document.querySelector('main').innerText")).match(/note \d+/g);
  assert.deepEqual(shown, [1, 2, 3].map((n) => `note ${last + n}`));
  assert.doesNotMatch(await tab.run("return document.querySelector('main').innerText"), /Catching up/);
});

test("text on its way shows a block at a time, and nothing already shown is drawn again", async () => {
  const { tab, scene } = await host.open("running");
  const live = (append: string) => tab.run(`meh.hear({ tell: "live", live: ${JSON.stringify({ live: "text", message: "live1", append })} }); await new Promise(requestAnimationFrame); await new Promise(requestAnimationFrame);`);
  const last = "[...document.querySelectorAll('.turn:last-child .agent')].at(-1)";
  const shown = () => tab.run<string>(`return ${last}.querySelector(".md").innerText.trim()`);
  await tab.run("document.querySelector('.turn:last-child .fold .act').click()");
  await live("First **pa");
  assert.equal(await shown(), "");
  await live("rt**.\n\nSecond");
  assert.equal(await shown(), "First part.");
  await tab.run(`window.kept = ${last}.querySelector('.md > :first-child')`);
  await live(" part.\n\n- one\n- tw");
  assert.equal(await shown(), "First part.\n\nSecond part.");
  const seq = scene.events.length + 1;
  await append(tab, { seq, at_ms: NOW, kind: "agent_message", id: "live1", content: [{ type: "text", text: "First **part**.\n\nSecond part.\n\n- one\n- two" }] }, { ...scene.summary, seq });
  await tab.until(`return ${last}.innerText.includes("two")`);
  assert.equal(await tab.run(`return kept.isConnected && kept === ${last}.querySelector('.md > :first-child')`), true);
  assert.equal((await tab.run<string>("return document.querySelector('.log').innerText")).split("Second part").length, 2);
  await live("late");
  assert.doesNotMatch(await tab.run("return document.querySelector('.log').innerText"), /late/);
});

test("don't resume, signing in, open links and threads go through the bridge", async () => {
  const paused = await host.open("paused");
  await paused.tab.run(`[...document.querySelectorAll("button")].find((b) => b.textContent === "Don't resume").click()`);
  assert.deepEqual((await calls(paused.tab)).map((call) => call.call), ["dontResume"]);
  const signedOut = await host.open("signedOut");
  await signedOut.tab.run(`[...document.querySelectorAll("button")].find((b) => b.textContent === "Sign in").click()`);
  assert.deepEqual((await calls(signedOut.tab)).map((call) => call.call), ["signIn"]);
  const { tab, scene } = await host.open("everything", { height: 4000 });
  await tab.run(`for (const words of ["the runbook", "refresh.rs", "Ask Claude to fix"]) [...document.querySelectorAll("a, button")].find((b) => b.textContent === words).click()`);
  const made = (await calls(tab)).map(({ token: _t, thread: _h, ...call }) => call);
  assert.deepEqual(made, [
    { call: "openLink", url: "https://example.com/runbook" },
    { call: "openPanel", name: "file", detail: "src/auth/refresh.rs:41" },
    { call: "askToFix", seq: seqOf(scene, (event) => event.kind === "pr_changed") },
  ]);
  assert.equal(await tab.run("return document.querySelectorAll('body [href]').length"), 0);
});

test("the place you're reading stays put, and the bottom is followed", async () => {
  const { tab, scene } = await host.open("long");
  const atBottom = "const b = document.querySelector('.scroll'); return b.scrollHeight - b.scrollTop - b.clientHeight < 2";
  assert.equal(await tab.run(atBottom), true);
  let seq = scene.events.length;
  const say = (words: string) => append(tab, { seq: ++seq, at_ms: NOW, kind: "agent_message", id: `x${seq}`, content: [{ type: "text", text: words }] }, { ...scene.summary, seq });
  await say("at the bottom");
  await tab.run(atRest);
  assert.equal(await tab.run(atBottom), true);

  await tab.run("document.querySelector('.scroll').scrollTop -= 3000");
  await tab.run(atRest);
  await tab.run(`window.reading = [...document.querySelectorAll(".entry")].find((entry) => entry.getBoundingClientRect().bottom > 300); window.top0 = reading.getBoundingClientRect().top`);
  await say("while you read");
  await tab.run("[...document.querySelectorAll('.turn')].findLast((turn) => turn.getBoundingClientRect().bottom < 0).style.paddingBottom = '400px'");
  await tab.run(atRest);
  assert.ok(Math.abs(await tab.run("return reading.getBoundingClientRect().top - top0")) < 2);
  assert.equal(await tab.run("return document.querySelector('.latest').hidden"), false);
  await tab.run("document.querySelector('.latest').click()");
  assert.equal(await tab.run(atBottom), true);
  assert.equal(await tab.run("return document.querySelector('.latest').hidden"), true);
});

test("the end stays in view when the window changes size", async () => {
  const { tab } = await host.open("long");
  const box = "document.querySelector('.scroll')";
  for (const [width, height] of [[420, 500], [1000, 700], [380, 400], [900, 640], [300, 640]]) {
    await tab.run(`${box}.style.width = '${width}px'; ${box}.style.height = '${height}px'; ${box}.scrollTop -= 1; await new Promise(requestAnimationFrame)`);
  }
  await tab.run(atRest);
  assert.equal(await tab.run(`const b = ${box}; return b.scrollHeight - b.scrollTop - b.clientHeight < 2`), true);
});

test("cards, the queue and a question end where the composer does, beside a scrollbar", async () => {
  const edges = (tab: Tab, selector: string) =>
    tab.run<number[]>(`const { left, right } = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect(); return [left, right]`);
  for (const [scene, onComposer] of [["queue", ".tray"], ["asksInLong", ".question"]] as const) {
    for (const [width, height, left, right] of [[1000, 300, 150, 850], [837, 300, 68.5, 768.5]] as const) {
      const { tab } = await host.open(scene, { width, height });
      await tab.until(`return document.querySelector(${JSON.stringify(onComposer)})?.offsetHeight`);
      assert.ok(await tab.run<number>("const b = document.querySelector('.scroll'); return b.offsetWidth - b.clientWidth"), "it has a scrollbar");
      assert.deepEqual(await edges(tab, onComposer), [left, right]);
      assert.deepEqual(await edges(tab, "main"), [left, right]);
    }
  }
  for (const width of [740, 360]) {
    const { tab } = await host.open("asksInLong", { width, height: 300 });
    assert.equal(await tab.run("const b = document.querySelector('.scroll'); return b.scrollWidth - b.clientWidth"), 0);
  }
});

test("every mark is on the edge everything starts on or inside its card, and its words are as far in", async () => {
  const marks = { queue: [".plan", ".tray"], handedOut: [".going"], needsYou: [".going"], heard: [".from"], waiting: [".waits"], background: [".going"], paused: [".log > .turn > .line"] };
  for (const [scene, places] of Object.entries(marks)) {
    for (const width of [1000, 360]) {
      const { tab } = await host.open(scene, { width, height: 900 });
      await tab.run(atRest);
      for (const place of places) {
        const from = await tab.run<number[][]>(`
          const edge = document.querySelector("main").getBoundingClientRect().left;
          return [...document.querySelectorAll(${JSON.stringify(`${place} .mark`)})].filter((mark) => mark.offsetWidth)
            .map((mark) => [mark, mark.parentElement.querySelector(".mark ~ :not(.grip)")].map((one) => Math.round(one.getBoundingClientRect().left - edge)));`);
        assert.ok(from.length, `${place} in ${scene} has a mark`);
        const inCard = [".plan", ".subthreads", ".going"].includes(place) ? (width === 360 ? 10 : 12) : 0;
        const inside = place === ".tray" ? 14 : inCard;
        for (const one of from) assert.deepEqual(one, [inside, inside + 22], `${place} in ${scene} at ${width}`);
      }
      await tab.close();
    }
  }
});

test("what arrives as the window changes size is shown", async () => {
  const { tab, scene } = await host.open("finished");
  const seq = scene.events.length + 1;
  const event = { seq, at_ms: NOW, kind: "user_message", id: "late", device: "01JDEVICE00000000000000002", content: [{ type: "text", text: "Here at last" }] };
  await tab.run(`
    meh.hear({ tell: "append", event: ${JSON.stringify(event)}, summary: ${JSON.stringify({ ...scene.summary, seq })} });
    const box = document.querySelector(".scroll");
    box.style.width = "600px";
    box.dispatchEvent(new Event("scroll"));
    await new Promise(requestAnimationFrame);
  `);
  assert.match(await tab.run<string>("return document.querySelector('.log > .turn:last-child').innerText"), /Here at last/);
  assert.deepEqual(tab.errors, []);
});

test("five hundred messages stay smooth", async (t) => {
  const open = async () => {
    const { tab, scene } = await host.open("long");
    const load = await tab.run<number>(`const a = performance.now(); meh.hear({ tell: "load", thread: ${JSON.stringify(scene.thread)}, summary: ${JSON.stringify(scene.summary)}, events: ${JSON.stringify(scene.events)}, place: null, sending: [], picturesHere: [] }); document.body.offsetHeight; return performance.now() - a`);
    return { tab, load };
  };
  const { tab, load } = await open();
  const frames = await tab.run<number[]>(`
    const took = [];
    for (let i = 0; i < 60; i++) {
      meh.hear({ tell: "live", live: { live: "text", message: "stream", append: "Some words of an answer, with \`code\`.\\n\\n" } });
      await new Promise(requestAnimationFrame);
      const a = performance.now();
      document.body.offsetHeight;
      await new Promise((r) => { const c = new MessageChannel(); c.port1.onmessage = r; c.port2.postMessage(0) });
      took.push(performance.now() - a);
    }
    return took;`);
  const quickest: number[] = Array(120).fill(Infinity);
  let passes = 0;
  for (; passes < 5 && Math.max(...quickest) >= 50; passes++) {
    const page = passes ? (await open()).tab : tab;
    for (const [i, before] of quickest.entries()) {
      const took = await page.processorTime(() => page.run(`document.querySelector(".scroll").scrollTop -= 400; await new Promise(requestAnimationFrame); await new Promise(requestAnimationFrame)`));
      quickest[i] = Math.min(before, took);
    }
  }
  const scroll = Math.max(...quickest);
  const slowest = Math.max(...frames);
  const middle = frames.toSorted((a, b) => a - b)[30]!;
  t.diagnostic(`load ${load.toFixed(0)} ms, streaming frames ${middle.toFixed(1)} ms, ${slowest.toFixed(1)} ms at worst, at most ${scroll.toFixed(1)} ms of processor time for a scroll, the quickest of ${passes}`);
  assert.ok(load < 1000, `load took ${load} ms`);
  assert.ok(middle < 16, `streaming frames take ${middle} ms`);
  assert.ok(scroll < 50, `a scroll took ${scroll} ms of processor time, however often`);
});

test("an app gets its input and result, and its calls go to the host and back", async () => {
  const { tab, scene } = await host.open("finished");
  await tab.until("return parseInt(document.querySelector('.stage').style.height) < 200");
  assert.equal(await tab.run("return document.querySelector('iframe').getAttribute('sandbox')"), "allow-scripts allow-forms");
  await tab.clickInFrame("#again");
  const [call] = await tab.until<any[]>("const a = posted.filter((m) => m.call === 'app'); return a.length && a");
  assert.deepEqual(call, { token: TOKEN, thread: scene.thread, call: "app", id: call.id, block: { seq: seqOf(scene, (event) => event.kind === "step"), index: 0 }, method: "tools/call", params: { name: "refresh_bench", arguments: { burst: 32 } } });
  const before = await tab.run("return document.querySelector('.stage').style.height");
  await tab.run(`meh.hear({ tell: "appReply", id: ${call.id}, reply: { result: { content: [{ type: "text", text: "${"long ".repeat(80)}" }] } } })`);
  await tab.until(`return document.querySelector('.stage').style.height !== ${JSON.stringify(before)}`);

  await tab.clickInFrame("#docs");
  await tab.until("return !document.querySelector('.ask-app').hidden");
  assert.match(await tab.run(text(".ask-app")), /Open https:\/\/example\.com\/bench\?/);
  await tab.inFrame("parent.postMessage({ jsonrpc: '2.0', id: 'nothing', method: 'resources/read' }, '*')");
  await tab.until("return posted.some((m) => m.call === 'app' && m.method === 'resources/read')");
  assert.equal((await calls(tab)).filter((c) => c.call === "openLink").length, 0);
  await tab.run("document.querySelector('.ask-app .main').click()");
  assert.equal((await calls(tab)).filter((c) => c.call === "openLink").length, 0, "a click that was meant for the app doesn't count");
  await tab.until("return !document.querySelector('.ask-app .main').disabled");
  await tab.run("document.querySelector('.ask-app .main').click()");
  await tab.until("return posted.some((m) => m.call === 'openLink' && m.url === 'https://example.com/bench')");

  await tab.clickInFrame("#say");
  await tab.until("return document.querySelector('.ask-app .main')?.disabled === false");
  assert.match(await tab.run(text(".ask-app")), /Send this as your message\? “Why was it 32 before\?”/);
  assert.equal((await calls(tab)).filter((c) => c.call === "app" && c.method === "ui/message").length, 0);
  await tab.run("document.querySelector('.ask-app .main').click()");
  const message = await tab.until<any>("return posted.find((m) => m.method === 'ui/message')");
  assert.deepEqual(message.params, { role: "user", content: [{ type: "text", text: "Why was it 32 before?" }] });
});

const besideAPage = (html: string) => (scene: Scene) => {
  const page = (id: number, text: string): Event => ({ seq: scene.events.length + 1, at_ms: NOW, kind: "shown", by: "show", content: [{ type: "resource", uri: `meh://shown/${id}`, mime: "text/html", data: { text } }] }) as Event;
  scene.events.push(page(1, "<script>parent.postMessage({ given: location.hash + window.name }, '*')</script>"));
  scene.events.push(page(2, html));
  scene.summary.seq = scene.events.length;
};
const HERE = "<p>Here</p><script>parent.postMessage({ given: 'Here' }, '*')</script>";
const GIVEN = "if (window === top) { window.given = []; addEventListener('message', ({ data }) => { if (typeof data?.given === 'string') given.push(data.given) }) }";
const LEAVES = (to: string) => `<p>Here</p><script>onmessage = ({ data }) => { if (!data.others) return; window.name = "secret"; const to = ${to}.replace(/#.*/, ""); const isItself = location.href.startsWith(to); location.href = to + "#secret"; if (isItself) location.reload() }</script>`;

test("a page that leaves for another's address, or its own again, reaches no page with what it knows", async () => {
  for (const to of ["data.others[0]", "location.href"]) {
    const { tab } = await host.open("paused", { before: GIVEN, height: 1600, servesEdited: true, edit: besideAPage(LEAVES(to)) });
    await tab.until("return given.length === 1 && document.querySelectorAll('iframe').length === 2");
    await tab.run(atRest);
    await tab.run("window.before = [...document.querySelectorAll('iframe')]; before[1].contentWindow.postMessage({ others: [before[0].src] }, '*')");
    await tab.until("const now = [...document.querySelectorAll('iframe')]; return now.length === 2 && now[0] === before[0] && now[1] !== before[1]");
    await tab.run(atRest);
    assert.doesNotMatch((await tab.run<string[]>("return given")).join(), /secret/, to);
    const addresses = await tab.run<string[]>("return [...before, document.querySelectorAll('iframe')[1]].map((frame) => frame.src.replace(/#.*/, ''))");
    assert.equal(new Set(addresses).size, 3, "it's loaded again from an address of its own");
    assert.deepEqual(tab.errors, []);
  }
});

test("a frame's address is given back when it goes, and a new one is asked for when it's back", async () => {
  const { tab } = await host.open("paused", { before: GIVEN, height: 1600, servesEdited: true, edit: besideAPage(HERE) });
  await tab.until("return given.length === 2");
  await tab.run(atRest);
  const of = (call: string) => tab.run<number[]>(`return posted.filter((said) => said.call === ${JSON.stringify(call)}).map(({ id }) => id)`);
  const first = await of("frame");
  assert.deepEqual([first.length, await of("leaveFrame")], [2, []]);
  await tab.run("document.querySelector('.scroll').style.height = '0'");
  await tab.until("return !document.querySelector('iframe')");
  assert.deepEqual(await of("leaveFrame"), first);
  await tab.run("document.querySelector('.scroll').style.height = ''");
  await tab.until("return given.length === 4 && document.querySelectorAll('iframe').length === 2");
  assert.equal(new Set(await of("frame")).size, 4);
  assert.equal(await tab.run("return given.slice(2).filter((said) => said === 'Here').length"), 1, "both are drawn again, each once");
});

test("a page that leaves as soon as it's there is loaded again once, and then says there was no answer", async () => {
  const { tab } = await host.open("paused", { before: GIVEN, height: 1600, servesEdited: true, edit: besideAPage(`${HERE}<script>location.reload()</script>`) });
  const isOver = (times: number) => tab.until(`return document.querySelectorAll('.still .link').length === 1 && given.filter((said) => said === 'Here').length === ${times}`);
  await isOver(2);
  await tab.run(atRest);
  assert.equal(await tab.run("return document.querySelector('.still .link').parentElement.textContent"), "No response. Try again");
  await tab.run("document.querySelector('.still .link').click()");
  await isOver(3);
  await tab.run("document.querySelector('.scroll').style.height = '0'");
  await tab.until("return !document.querySelector('iframe, .still .link')");
  await tab.run("document.querySelector('.scroll').style.height = ''");
  await isOver(5);
  assert.equal(await tab.run("return document.querySelectorAll('iframe').length"), 1, "the page beside it stays");
});

test("a page whose address never comes says there was no answer, and can be tried again", async () => {
  const silent = `if (window === top) { const { heard } = window; window.heard = (said) => (said.call === "frame" && window.hurries ? posted.push(said) : heard(said)) }`;
  const { tab } = await host.open("paused", { before: GIVEN + HURRIES + silent, height: 1600, servesEdited: true, edit: besideAPage(HERE) });
  await tab.until("return document.querySelectorAll('.still .link').length === 2");
  assert.equal(await tab.run("return document.querySelector('.still .link').parentElement.textContent"), "No response. Try again");
  await tab.run("window.hurries = false; for (const again of document.querySelectorAll('.still .link')) again.click()");
  await tab.until("return given.length === 2 && document.querySelectorAll('iframe').length === 2");
});

const stageHeight = "parseInt(document.querySelector('.stage').style.height)";

test("a page an agent made is as tall as what's in it, and grows with it", async () => {
  const { tab } = await host.open("shownPages");
  await tab.until(`return ${stageHeight} !== 240`);
  await tab.untilInFrame("return document.readyState === 'complete' && document.documentElement.scrollHeight === innerHeight");
  const height = await tab.run<number>(`return ${stageHeight}`);
  await tab.clickInFrame("#more");
  await tab.until(`return ${stageHeight} > ${height + 200}`);
  assert.equal(await tab.run("return document.querySelector('.cover').hidden"), true, "what you use isn't cut under your hands");
  assert.deepEqual(tab.errors, []);
});

test("a page that grows while a finger drags its slider isn't cut under it", async () => {
  const { tab } = await host.open("asksAboutPage", { width: 390, height: 1500, platform: "mobile" });
  await tab.until(isLaidOut);
  await tab.run(atRest);
  await tab.fingers(".stage", [{ x: -80, y: -8 }], [{ x: 40, y: -8 }]);
  await tab.until(`return ${stageHeight} > 400`);
  assert.equal(await tab.run("return document.querySelector('.cover').hidden"), true);
});

test("a page that grows by itself is cut, also once a finger scrolled past it", async () => {
  const { tab } = await host.open("shownPages", { height: 300 });
  await tab.isTouched();
  await tab.until(`return ${stageHeight} !== 240`);
  await tab.run(atRest);
  const from = await tab.run<number>("return document.querySelector('.scroll').scrollTop");
  await tab.fingers(".stage", [{ x: 0, y: -20 }], [{ x: 0, y: 80 }]);
  await tab.until(`return document.querySelector('.scroll').scrollTop < ${from} - 20`);
  await tab.inFrame("document.body.insertAdjacentHTML('beforeend', '<p>More</p>'.repeat(20))");
  await tab.until("return !document.querySelector('.cover').hidden");
});

test("a page as tall as its frame doesn't push it taller and taller", async () => {
  const { tab } = await host.open("tallPage");
  await tab.until(`return ${stageHeight} > 240`);
  await tab.run(atRest);
  assert.equal(await tab.run(`return ${stageHeight}`), 304);
});

test("a page that loads before its frame has a size still gets its height", async () => {
  const { tab } = await host.open("tallPage", {
    before: `if (window === top) new MutationObserver(() => {
      const frame = document.querySelector("iframe");
      if (!frame || window.unsized) return;
      window.unsized = frame;
      frame.style.display = "none";
    }).observe(document, { childList: true, subtree: true })`,
  });
  const loadedAt = await tab.untilInFrame<number[]>("return performance.getEntriesByType('navigation')[0].loadEventEnd > 0 && [innerWidth, innerHeight]");
  assert.deepEqual(loadedAt, [0, 0]);
  await tab.run(`${frame} unsized.style.removeProperty("display")`);
  await tab.until(`return ${stageHeight} === 304`);
  await tab.run(atRest);
  assert.equal(await tab.run(`return ${stageHeight}`), 304);
});

test("a page that isn't laid out yet doesn't say it's 0 high", async () => {
  const { tab } = await host.open("tallPage", {
    before: `if (window !== top) {
      const hidden = new CSSStyleSheet();
      hidden.replaceSync("html { display: none }");
      document.adoptedStyleSheets = [hidden];
      addEventListener("load", () => requestAnimationFrame(() => requestAnimationFrame(() => (document.adoptedStyleSheets = []))));
    } else {
      window.sizes = [];
      addEventListener("message", ({ data }) => { if (data?.method === "ui/notifications/size-changed") sizes.push(data.params.height); });
    }`,
  });
  await tab.until("return sizes.length > 0");
  await tab.run(atRest);
  assert.deepEqual(await tab.run("return sizes"), [304]);
});

test("a page an agent made wears the app's theme, and changes with it", async () => {
  const { tab } = await host.open("shownPages", { theme: "meh_light" });
  const wears = "const s = getComputedStyle(document.body); return [s.color, s.fontFamily.split(',')[0], getComputedStyle(document.documentElement).colorScheme]";
  await tab.until(`return ${stageHeight} !== 240`);
  assert.deepEqual(await tab.inFrame(wears), ["rgb(41, 42, 44)", "Geist", "light"]);
  await tab.run(`meh.hear({ tell: 'look', look: ${JSON.stringify(looks.meh_dark)} })`);
  await tab.run(atRest);
  assert.deepEqual(await tab.inFrame(wears), ["rgb(221, 219, 216)", "Geist", "dark"]);
});

test("a heading in a page an agent made has the page's own colour", async () => {
  const { tab } = await host.open("shownPages", { theme: "meh_dark" });
  await tab.until(`return ${stageHeight} !== 240`);
  const checked = `
    document.body.style.color = 'rgb(1, 2, 3)';
    const heading = document.body.appendChild(document.createElement('h3'));
    const pre = document.body.appendChild(document.createElement('pre'));
    pre.style.background = '#fff';
    pre.textContent = 'code';
    const ol = document.body.appendChild(document.createElement('ol'));
    ol.start = 1998;
    ol.innerHTML = '<li>Label<ol type="1"><li>Explicit<ol type="A"><li>Alpha</li></ol></li></ol><ol><li>Auto</li></ol></li>';
    const [typedOl, alphaOl, autoOl] = ol.querySelectorAll('ol');
    const nestedQ = document.body.appendChild(document.createElement('blockquote'));
    nestedQ.innerHTML = '<p>One</p><blockquote><p>Two</p><blockquote><p>Three</p></blockquote></blockquote>';
    const [q1, q3] = [nestedQ, nestedQ.querySelector('blockquote blockquote')];
    const rtl = document.body.appendChild(document.createElement('div'));
    rtl.dir = 'rtl';
    rtl.innerHTML = '<blockquote><p>مرحبا</p></blockquote><table><thead><tr><th>عمود</th><th>ثاني</th></tr></thead><tbody><tr><td>قيمة</td><td>ب</td></tr></tbody><tfoot><tr><td>مجموع</td><td>1</td></tr></tfoot></table>';
    const dl = document.body.appendChild(document.createElement('dl'));
    dl.innerHTML = '<dt>Key</dt><dd>Press <kbd>R</kbd></dd>';
    const authorStyle = document.head.appendChild(document.createElement('style'));
    authorStyle.textContent = '.custom td { padding: 12px; }';
    const customTable = document.body.appendChild(document.createElement('table'));
    customTable.className = 'custom';
    customTable.innerHTML = '<tbody><tr><td>A</td><td>B</td></tr></tbody>';
    const q = getComputedStyle(rtl.querySelector('blockquote'));
    const ths = [...rtl.querySelectorAll('th')];
    const tfootTd = getComputedStyle(rtl.querySelector('tfoot td'));
    const kbd = getComputedStyle(dl.querySelector('kbd'));
    const customLastPadRight = parseFloat(getComputedStyle(customTable.querySelectorAll('td')[1]).paddingRight);
    return {
      heading: getComputedStyle(heading).color,
      pre: getComputedStyle(pre).color,
      olIndent: parseFloat(getComputedStyle(ol).paddingInlineStart),
      typedOlStyle: getComputedStyle(typedOl).listStyleType,
      alphaOlStyle: getComputedStyle(alphaOl).listStyleType,
      autoOlStyle: getComputedStyle(autoOl).listStyleType,
      markerColor: getComputedStyle(ol.querySelector('li'), '::marker').color,
      q1Size: parseFloat(getComputedStyle(q1).fontSize),
      q3Size: parseFloat(getComputedStyle(q3).fontSize),
      rtlQuoteRightPad: parseFloat(q.paddingRight),
      rtlQuoteLeftPad: parseFloat(q.paddingLeft),
      rtlThAlign: getComputedStyle(ths[0]).textAlign,
      thVerticalAlign: getComputedStyle(ths[0]).verticalAlign,
      lastThInlineEnd: parseFloat(getComputedStyle(ths[1]).paddingInlineEnd),
      customLastPadRight,
      tfootBorderTop: parseFloat(tfootTd.borderTopWidth),
      ddPadStart: parseFloat(getComputedStyle(dl.querySelector('dd')).paddingInlineStart),
      kbdBorder: parseFloat(kbd.borderTopWidth),
    };
  `;
  const result = await tab.inFrame<{
    heading: string;
    pre: string;
    olIndent: number;
    typedOlStyle: string;
    alphaOlStyle: string;
    autoOlStyle: string;
    markerColor: string;
    q1Size: number;
    q3Size: number;
    rtlQuoteRightPad: number;
    rtlQuoteLeftPad: number;
    rtlThAlign: string;
    thVerticalAlign: string;
    lastThInlineEnd: number;
    customLastPadRight: number;
    tfootBorderTop: number;
    ddPadStart: number;
    kbdBorder: number;
  }>(checked);
  assert.equal(result.heading, "rgb(1, 2, 3)");
  assert.equal(result.pre, "rgb(1, 2, 3)");
  assert.ok(result.olIndent >= 36, `expected ol indent >= 36, got ${result.olIndent}`);
  assert.equal(result.typedOlStyle, "decimal");
  assert.equal(result.alphaOlStyle, "upper-alpha");
  assert.equal(result.autoOlStyle, "lower-alpha");
  assert.notEqual(result.markerColor, "rgb(1, 2, 3)");
  assert.equal(result.q1Size, result.q3Size);
  assert.equal(result.rtlQuoteRightPad, 14);
  assert.equal(result.rtlQuoteLeftPad, 0);
  assert.equal(result.rtlThAlign, "start");
  assert.equal(result.thVerticalAlign, "bottom");
  assert.equal(result.lastThInlineEnd, 0);
  assert.equal(result.customLastPadRight, 12);
  assert.ok(result.tfootBorderTop > 0);
  assert.equal(result.ddPadStart, 16);
  assert.ok(result.kbdBorder > 0);
});

const lays = `const card = [...document.querySelectorAll(".card")].at(-1), stage = card.querySelector(".stage"), frame = card.querySelector("iframe"), more = card.querySelector(".card-fold");
  return frame && { stage: stage.clientHeight, page: frame.clientHeight, inert: frame.inert, more: more.hidden ? "" : more.textContent }`;
type Lays = { stage: number; page: number; inert: boolean; more: string };
const isLaidOut = `return ${stageHeight} !== 240 && [...document.querySelectorAll("iframe")].at(-1)?.clientHeight > 400`;

test("a small page works in the thread, and a tall one is cut until you ask for all of it", async () => {
  const { tab } = await host.open("asksAboutPage", { height: 2000 });
  await tab.until(isLaidOut);
  await tab.run(atRest);
  assert.deepEqual(await tab.run("const f = document.querySelector('iframe'); return [f.inert, f.clientHeight === f.closest('.stage').clientHeight, document.querySelector('.cover').hidden]"), [false, true, true]);
  const cut = await tab.run<Lays>(lays);
  assert.deepEqual([cut.stage, cut.inert, cut.more], [320, true, "Show all"]);
  const show = () => tab.run(`[...document.querySelectorAll(".card-fold")].at(-1).click(); ${atRest}`);
  await show();
  assert.deepEqual(await tab.run<Lays>(lays), { stage: cut.page, page: cut.page, inert: false, more: "Show less" });
  await show();
  assert.deepEqual(await tab.run<Lays>(lays), cut);
  await tab.run("[...document.querySelectorAll('.cover')].at(-1).click(); document.querySelector('.asks-about').click()");
  await tab.run("[...document.querySelectorAll('.cover')].at(-1).dispatchEvent(new MouseEvent('click', { bubbles: true, ctrlKey: true }))");
  const opened = (await calls(tab)).flatMap((call) => (call.call === "openPanel" ? [[call.name, call.detail, !!call.inTab]] : []));
  assert.deepEqual(opened, [["attachment", "7/0", false], ["attachment", "7/0", false], ["attachment", "7/0", true]]);
});

test("a phone cuts a page lower, and opens all of it in the panel", async () => {
  const { tab } = await host.open("asksAboutPage", { width: 390, platform: "mobile" });
  await tab.until(isLaidOut);
  assert.equal(await tab.run("return document.documentElement.scrollWidth"), 390);
  const cut = await tab.run<Lays>(lays);
  assert.deepEqual([cut.stage, cut.more], [240, ""]);
  for (const opens of [".asks-about", ".cover:not([hidden])", ".card-open"]) {
    await tab.run(`[...document.querySelectorAll(${JSON.stringify(opens)})].at(-1).click()`);
  }
  const opened = (await calls(tab)).flatMap((call) => (call.call === "openPanel" ? [[call.name, call.detail]] : []));
  assert.deepEqual(opened, Array(3).fill(["attachment", "7/0"]));
});

const KEEPS_WHAT_IT_DREW = `const got = HTMLCanvasElement.prototype.getContext;
  HTMLCanvasElement.prototype.getContext = function (kind, options) { return got.call(this, kind, { ...options, preserveDrawingBuffer: true }) };`;
const drawing = "return [...(document.querySelector('canvas')?.toDataURL() ?? '')].reduce((sum, char) => (sum * 31 + char.charCodeAt(0)) >>> 0, 0)";
const drawsOtherThan = (before: number) => `${drawing.replace("return ", "const now = ")}; return now !== ${before} && now`;
const only = (name: string) => (scene: Scene) => {
  scene.events = scene.events.map((event): Event => {
    if (event.kind !== "shown") return event;
    const content = event.content.filter((block) => block.type === "resource" && block.uri.endsWith(`/${name}`));
    return content.length ? { ...event, content } : { seq: event.seq, at_ms: event.at_ms, kind: "note", text: "Another one" };
  });
};

async function drawn(tab: Tab): Promise<number> {
  await tab.run(`${atRest} document.querySelector(".opens-viewer").click();`);
  await tab.until("return document.querySelector('.viewed.live')");
  await tab.untilInFrame("return document.querySelector('canvas')?.clientWidth === innerWidth");
  await tab.run(atRest);
  return tab.inFrame<number>(drawing);
}

test("a model turns under the pointer, and the wheel zooms it while the conversation stays", async () => {
  const { tab } = await host.open("models", { before: KEEPS_WHAT_IT_DREW, height: 380, edit: only("pawn.glb") });
  const first = await drawn(tab);
  assert.equal(await tab.run(`return ${stageHeight}`), 320);
  await tab.mouse(".stage", { x: 80, y: 0 });
  const turned = await tab.untilInFrame<number>(drawsOtherThan(first));
  const from = await tab.run<number>("return document.querySelector('.scroll').scrollTop");
  await tab.wheel(".stage", -60);
  await tab.untilInFrame(drawsOtherThan(turned));
  await tab.run(atRest);
  assert.equal(await tab.run("return document.querySelector('.scroll').scrollTop"), from);
  assert.deepEqual(tab.errors, []);
});

test("a finger that goes down over a model scrolls, and one that goes across turns it", async () => {
  const { tab } = await host.open("models", { before: KEEPS_WHAT_IT_DREW, width: 390, height: 380, platform: "mobile", edit: only("pawn.glb") });
  const first = await drawn(tab);
  const from = await tab.run<number>("return document.querySelector('.scroll').scrollTop");
  await tab.fingers(".stage", [{ x: 0, y: -60 }], [{ x: 0, y: 40 }]);
  await tab.until(`return document.querySelector('.scroll').scrollTop < ${from} - 20`);
  assert.equal(await tab.inFrame(drawing), first);
  await tab.run(atRest);
  await tab.run(`document.querySelector(".scroll").scrollTop = 0; ${atRest}`);
  await tab.fingersInFrame(".stage", [{ x: -60, y: 0 }], [{ x: 60, y: 0 }]);
  await tab.untilInFrame(drawsOtherThan(first));
});

test("a model that moves only does once it's asked to", async () => {
  const { tab } = await host.open("models", { before: KEEPS_WHAT_IT_DREW, edit: only("pawn-jumping.glb") });
  const still = await drawn(tab);
  await tab.run(atRest);
  assert.equal(await tab.inFrame(drawing), still);
  await tab.clickInFrame("button");
  await tab.untilInFrame(drawsOtherThan(still));
  await tab.clickInFrame("button");
  assert.equal(await tab.inFrame("return document.querySelector('button').title"), "Play");
});

test("a model that can't be read says so, at the same size", async () => {
  const { tab } = await host.open("brokenModel");
  await tab.untilInFrame("return /can't be shown/.test(document.body?.textContent)");
  assert.equal(await tab.run(`return ${stageHeight}`), 320);
});

test("a picture that can't be had says so", async () => {
  const { tab, scene } = await host.open("finished");
  const seq = scene.summary.seq + 1;
  const image = { type: "image", mime: "image/png", data: { blob: { id: "gone", bytes: 9 } } };
  await append(tab, { seq, at_ms: NOW, kind: "shown", by: "show", content: [image] }, { ...scene.summary, seq });
  await tab.until("return [...document.querySelectorAll('.gallery figcaption')].some((n) => n.textContent.startsWith(\"Couldn't load content\"))");
});

test("a file that isn't text can be saved but not copied", async () => {
  const { tab, scene } = await host.open("finished");
  const seq = scene.summary.seq + 1;
  const file = (uri: string, mime: string, data: object) => ({ type: "resource", uri, mime, data });
  const content = [file("a.zip", "application/zip", { base64: "aGk=" }), file("a.json", "application/json", { base64: "e30=" })];
  await append(tab, { seq, at_ms: NOW, kind: "shown", by: "show", content }, { ...scene.summary, seq });
  const offers = "return ['a.zip', 'a.json'].map((name) => ['Copy', 'Save'].filter((label) => document.querySelector(`[aria-label='${label} ${name}']`)).join())";
  await tab.until("return document.querySelector(\"[aria-label='Save a.zip']\")");
  assert.deepEqual(await tab.run(offers), ["Save", "Copy,Save"]);
});

const givenApart = (id: string) => ({
  edit: ({ events }: { events: unknown[] }) => {
    for (const event of events as { result?: { type: string }[] }[])
      for (const block of event.result ?? []) if (block.type === "app") Object.assign(block, { input: null, result: null, given: { blob: { id, bytes: 90_000, text: true } } });
  },
});

test("an app gets a big input and result that are kept apart, and makes way once they're cleared", async () => {
  const { tab } = await host.open("finished", givenApart("blob-given"));
  await tab.until("return parseInt(document.querySelector('.stage').style.height) < 200");
  assert.deepEqual(tab.errors, []);

  const { tab: later } = await host.open("finished", givenApart("cleared-given"));
  await later.until("return document.querySelector('.gone')");
  assert.equal(await later.run("return document.querySelectorAll('iframe').length"), 0);
  assert.match(await later.run<string>("return document.querySelector('.gone').textContent"), / expired$/);
});

test("an app hears of another theme only once it's ready", async () => {
  const { tab } = await host.open("finished", {
    before: `if (window === top) addEventListener("message", (event) => {
      if (event.data?.method !== "ui/notifications/initialized" || window.isHeld) return;
      event.stopImmediatePropagation();
      window.isHeld = true;
    }); else {
      window.got = [];
      addEventListener("message", ({ data }) => got.push(data.method));
    }`,
  });
  const darker = `meh.hear({ tell: 'look', look: ${JSON.stringify(looks.meh_dark)} })`;
  await tab.until("return window.isHeld");
  await tab.run(darker);
  await tab.inFrame("parent.postMessage({ jsonrpc: '2.0', method: 'ui/notifications/initialized' }, '*')");
  await tab.untilInFrame("return got.includes('ui/notifications/tool-result')");
  await tab.run(darker);
  await tab.untilInFrame("return got.at(-1) === 'ui/notifications/host-context-changed'");
  assert.deepEqual(await tab.inFrame("return got.filter(Boolean)"), ["ui/notifications/tool-input", "ui/notifications/tool-result", "ui/notifications/host-context-changed"]);
});

test("one block on its own fills the page, and an app knows it", async () => {
  const { tab, scene } = await host.open("finished");
  const seq = seqOf(scene, (event) => event.kind === "step");
  const step = scene.events.find((event) => event.seq === seq) as unknown as { result: { type: string }[] };
  assert.equal(step.result[0]!.type, "app");
  await tab.run(`meh.hear({ tell: "only", thread: ${JSON.stringify(scene.thread)}, hasExpired: false, at: { seq: ${seq}, index: 0 }, block: ${JSON.stringify(step.result[0])} })`);
  const [width, height, inside] = await tab.until<number[]>(
    "const f = document.querySelector('.whole iframe'); return f && [f.clientWidth, f.clientHeight, innerWidth, innerHeight]",
  );
  assert.equal(width, inside);
  assert.ok(height! > 850, `${height}`);
  assert.equal(await tab.run("return document.querySelectorAll('.log, h1').length"), 0);
});

test("it says why the agent is waiting, until something arrives", async () => {
  const { tab, scene } = await host.open("finished");
  const words = "return (document.querySelector('.turn:last-child .now-line')?.innerText ?? '')";
  const seq = scene.summary.seq;
  await append(tab, { seq: seq + 1, at_ms: NOW, kind: "turn_finished", outcome: "finished", usage: {} }, { ...scene.summary, seq: seq + 1 });
  await append(tab, { seq: seq + 2, at_ms: NOW, kind: "turn_started" }, { ...scene.summary, seq: seq + 2 });
  await tab.run(`meh.hear({ tell: "live", live: { live: "trouble", text: "Can't reach Anthropic. Trying again." } })`);
  await tab.until(`${words}.includes("Can't reach Anthropic. Trying again.")`);
  await tab.run(`meh.hear({ tell: "live", live: { live: "text", message: "after", append: "Here" } })`);
  await tab.until(`${words}.includes("Trying again") === false`);
});

test("a turn on a device that went offline stands still until it's back", async () => {
  const { tab, scene } = await host.open("running");
  await tab.run(`document.querySelector(".fold .act").click(); ${frame}`);
  const looks = () => tab.run<{ said: string; moves: number }>(`return {
    said: document.querySelector(".log").innerText,
    moves: document.getAnimations().filter((one) => one.animationName === "flash" && !one.effect.target.closest(".subthread")).length,
  }`);
  const goes = (away_since_ms: number | null) => tab.run(`meh.hear({ tell: "summary", summary: ${JSON.stringify({ ...scene.summary, away_since_ms })} }); ${frame}`);
  assert.ok((await looks()).moves > 0);
  await goes(scene.events[0]!.at_ms + 3_600_000);
  const before = await looks();
  assert.match(before.said, /Offline\./);
  assert.match(before.said, /Working for (59m|1h)/, "until it went offline");
  assert.equal(before.moves, 0);
  await tab.run(`passes(90_000); ${frame}`);
  assert.deepEqual(await looks(), before);
  await goes(null);
  const after = await looks();
  assert.doesNotMatch(after.said, /Offline\./);
  assert.ok(after.moves > 0);
});

test("only apps on screen run", async () => {
  const { tab } = await host.open("finished", {
    edit: (scene) => {
      for (let i = 0; i < 12; i++) scene.events.push({ seq: scene.events.length + 1, at_ms: NOW, kind: "user_message", id: `f${i}`, device: null, content: [{ type: "text", text: "More.\n\nAnd more." }] } as Event);
      scene.summary.seq = scene.events.length;
    },
  });
  await tab.run(atRest);
  assert.equal(await tab.run("return document.querySelectorAll('iframe').length"), 0);
  assert.match(await tab.run(text(".stage")), /32 calls before, 1 after\./);
  await tab.run("document.querySelector('.stage').scrollIntoView({ block: 'center' })");
  await tab.until("return document.querySelectorAll('iframe').length === 1");
  await tab.run("document.querySelector('.scroll').scrollTop = 1e9");
  await tab.until("return document.querySelectorAll('iframe').length === 0");
  assert.deepEqual(tab.errors, []);
});

test("a thread opens where you left it, or at the end if that's gone", async () => {
  const { tab, scene } = await host.open("long");
  await tab.run("document.querySelector('.scroll').scrollTop -= 3000");
  await tab.until("return posted.some((m) => m.call === 'place' && m.place)");
  const place = await tab.run<{ key: string; offset: number }>("return posted.findLast((m) => m.call === 'place').place");
  assert.ok(place.offset < 900, `it remembers something ${place.offset} down a window of 900`);
  const box = "document.querySelector('.scroll')";
  const load = (at: object | null) => tab.run(`meh.hear({ tell: "load", thread: ${JSON.stringify(scene.thread)}, summary: ${JSON.stringify(scene.summary)}, events: ${JSON.stringify(scene.events)}, place: ${JSON.stringify(at)}, sending: [], picturesHere: [] })`);
  const top = `return document.querySelector('.entry[data-key="${place.key}"], .turn[data-key="${place.key}"]').getBoundingClientRect().top - document.querySelector('.scroll').getBoundingClientRect().top`;
  await load(null);
  await load(place);
  assert.ok(Math.abs((await tab.run(top)) - place.offset) < 2);
  await tab.run(`${box}.style.width = '1px'; ${box}.style.height = '1px'; await new Promise(requestAnimationFrame)`);
  await load(place);
  await tab.run(`await new Promise(requestAnimationFrame); ${box}.style.width = ${box}.style.height = ''; await new Promise(requestAnimationFrame)`);
  await tab.run(atRest);
  const off = (await tab.run(top)) - place.offset;
  assert.ok(Math.abs(off) < 2, `off by ${off}`);
  await load({ key: "gone", offset: 0 });
  assert.equal(await tab.run("const b = document.querySelector('.scroll'); return b.scrollHeight - b.scrollTop - b.clientHeight < 2"), true);
});

test("a thread you left between two turns opens there, also when its window had no size yet", async () => {
  const { tab, scene } = await host.open("long");
  const box = "document.querySelector('.scroll')";
  await tab.run(`${box}.style.width = '1px'; ${box}.style.height = '1px'; await new Promise(requestAnimationFrame)`);
  await tab.run(`meh.hear({ tell: "load", thread: ${JSON.stringify(scene.thread)}, summary: ${JSON.stringify(scene.summary)}, events: ${JSON.stringify(scene.events)}, place: { key: "u239", offset: 60 }, sending: [], picturesHere: [] })`);
  await tab.run(`await new Promise(requestAnimationFrame); ${box}.style.width = ${box}.style.height = ''; await new Promise(requestAnimationFrame)`);
  await tab.run(atRest);
  assert.equal(await tab.run(`return Math.round(document.querySelector('.entry[data-key="u239"]').getBoundingClientRect().top - ${box}.getBoundingClientRect().top)`), 60);
});

test("a mistake in the page is told to the host, and a late resize isn't one", async () => {
  const { tab } = await host.open("finished");
  await tab.run(`
    dispatchEvent(new ErrorEvent("error", { message: "ResizeObserver loop completed with undelivered notifications." }));
    const error = new TypeError("no such block");
    dispatchEvent(new ErrorEvent("error", { message: error.message, error }));
  `);
  const told = (await calls(tab)).filter((call) => call.call === "broke");
  assert.deepEqual(told.map(({ kind, error }) => [kind, error]), [["TypeError", "no such block"]]);
  assert.match(told[0]?.stack ?? "", /TypeError/);
});

test("keys the page has no use for go to the host", async () => {
  const { tab } = await host.open("finished");
  const sent = async () => (await calls(tab)).filter((call) => call.call === "key").map((call) => call.key);
  for (const key of ["ArrowDown", " ", "k"]) await tab.key(key);
  assert.deepEqual(await sent(), ["k"]);
  for (const key of [" ", "2", "ArrowLeft"]) await tab.key(key);
  assert.deepEqual(await sent(), ["k", " ", "2", "ArrowLeft"]);
  await tab.run("document.body.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))");
  await tab.key("ArrowDown");
  assert.equal((await sent()).length, 4);
  const press = (options: object) => tab.run(`document.body.dispatchEvent(new KeyboardEvent("keydown", ${JSON.stringify({ bubbles: true, ...options })}))`);
  await press({ key: "Tab" });
  await press({ key: "Escape", repeat: true });
  assert.equal((await sent()).length, 4);
  for (const left of [{ key: " ", altKey: true }, { key: "Insert", ctrlKey: true }]) await press(left);
  assert.equal((await sent()).length, 4);
  await press({ key: "Tab", ctrlKey: true });
  assert.equal((await sent()).at(-1), "Tab");
  await tab.run("document.body.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))");
  await press({ key: "ArrowLeft", altKey: true });
  assert.equal((await sent()).at(-1), "Tab");
  for (const key of ["2", "]"]) await press({ key, metaKey: true });
  assert.deepEqual((await sent()).slice(-2), ["2", "]"]);
});

test("a key for the window goes to the host from anywhere, and only on a desktop", async () => {
  const press = (on: string, options: object) => `document.querySelector('${on}').dispatchEvent(new KeyboardEvent("keydown", ${JSON.stringify({ bubbles: true, cancelable: true, ...options })}))`;
  const keys = async ({ tab }: Awaited<ReturnType<typeof host.open>>) => (await calls(tab)).filter((call) => call.call === "key").map((call) => call.key);
  const desktop = await host.open("gallery", { height: 1700 });
  await desktop.tab.run("document.querySelector('.tile').click()");
  for (const options of [{ key: "F11" }, { key: "F4", altKey: true }, { key: "F5" }]) await desktop.tab.run(press("body", options));
  assert.equal(await desktop.tab.run("return document.querySelector('.viewer').open"), true);
  assert.deepEqual(await keys(desktop), ["F11", "F4"]);
  const phone = await host.open("finished", { width: 390, platform: "mobile" });
  for (const options of [{ key: "ArrowLeft", altKey: true }, { key: "ArrowDown" }]) assert.equal(await phone.tab.run(`return ${press("body", options)}`), true);
  assert.deepEqual(await keys(phone), []);
});

test("Esc closes what's open in the page, and the host hears whether something is", async () => {
  const { tab } = await host.open("gallery", { height: 1700 });
  const heard = async () => (await calls(tab)).flatMap<string | boolean>((call) => (call.call === "closable" ? [call.on] : call.call === "key" || call.call === "released" ? [call.call] : []));
  const isOpen = () => tab.run<boolean>("return document.querySelector('.viewer')?.open ?? false");
  const look = () => tab.run("document.querySelector('.tile').click()");
  await look();
  assert.deepEqual(await heard(), [true]);
  await tab.run("meh.hear({ tell: 'dismiss' })");
  assert.equal(await isOpen(), false);
  assert.deepEqual(await heard(), [true, false]);
  await look();
  await tab.key("Escape");
  assert.equal(await isOpen(), false);
  assert.deepEqual(await heard(), [true, false, true, false, "released"]);
  await tab.key("Escape");
  assert.deepEqual((await heard()).slice(5), ["key", "released"]);
});

test("switching threads leaves nothing of the last one", async () => {
  const { tab } = await host.open("finished");
  await tab.until("return document.querySelectorAll('iframe').length === 1");
  const other = (await host.open("paused")).scene;
  await tab.run(`meh.hear({ tell: "load", thread: ${JSON.stringify(other.thread)}, summary: ${JSON.stringify(other.summary)}, events: ${JSON.stringify(other.events)}, place: null, sending: [], picturesHere: [] })`);
  assert.equal(await tab.run("return document.querySelectorAll('iframe').length"), 0);
  assert.equal(await tab.run("return document.title"), "Settings page redesign");
  assert.doesNotMatch(await tab.run(text(".log")), /single-flight/);
});

test("hostile markdown can't make an element, run a script or reach the network", async () => {
  const { tab } = await host.open("hostile", { height: 3000 });
  await tab.run("document.querySelector('.fold .act')?.click()");
  await tab.run(atRest);
  const log = await tab.run<{ made: string[]; pictures: string[]; handlers: number; text: string }>(`
    const all = [...document.querySelectorAll("main *")];
    return {
      made: all.filter((n) => /^(script|style|link|object|embed|form|base|meta)$/i.test(n.localName) || (n.localName === "a" && n.hasAttribute("href"))).map((n) => n.outerHTML),
      pictures: [...document.querySelectorAll("img")].map((n) => n.src.slice(0, 24)),
      handlers: all.filter((n) => [...n.attributes].some((a) => a.name.startsWith("on"))).length,
      text: document.querySelector(".agent").innerText,
    }`);
  assert.deepEqual(log.made, []);
  assert.equal(log.handlers, 0);
  assert.deepEqual(log.pictures, ["data:image/svg+xml;chars"]);
  assert.match(log.text, /<script>pwned\(\)<\/script><img src=x onerror="pwned\(\)">/);
  assert.match(log.text, /https:\/\/github\.com\/login \(evil\.example\)/);
  assert.equal(await tab.run("return window.wasPwned ?? false"), false);

  await tab.run("document.querySelectorAll('a.link').forEach((a) => a.click()); document.querySelectorAll('.actions button').forEach((b) => b.click())");
  const urls = (await calls(tab)).flatMap((call) => (call.call === "openLink" ? [call.url] : []));
  assert.ok(urls.length > 0);
  for (const url of urls) assert.match(url, /^https?:\/\//);
  assert.equal(await tab.run("return window.wasPwned ?? false"), false);
  assert.equal(await tab.run("return location.pathname"), "/conversation.html");
});

test("the dev host shows a thread and fills the gap it makes", async () => {
  const { tab, server } = await host.open("paused");
  await tab.send("Page.navigate", { url: server.url });
  const inside = "document.getElementById('page')?.contentDocument";
  await tab.until(`return ${inside}?.title === "Fix token refresh race"`);
  await tab.run("document.getElementById('gap').click()");
  await tab.until(`return ${inside}.querySelector(".log").textContent.includes("This one was skipped.So was this one.This one arrived")`);
  assert.deepEqual(tab.errors, []);
});

test("even a script that got in couldn't turn a string into markup", async () => {
  const { tab, server } = await host.open("question");
  assert.equal(await tab.run("try { document.body.innerHTML = '<b>x</b>'; return 'made' } catch (e) { return e.name }"), "TypeError");
  assert.equal(await tab.run("const s = document.createElement('script'); s.append('window.ran = 1'); document.body.append(s); return window.ran ?? 'blocked'").catch(() => "blocked"), "blocked");
  assert.equal(await tab.run(`return fetch("${server.url.replace("localhost", "127.0.0.1")}leak").then(() => "sent", () => "blocked")`), "blocked");
});

test("a hostile app can't reach the page, the bridge or the network", async (t) => {
  const { tab, server } = await host.open("hostile", {
    height: 3000,
    before: `window.tallest = new Map(); new MutationObserver((changes) => {
      for (const { target } of changes) if (target.matches(".stage, .stage iframe")) tallest.set(target, Math.max(tallest.get(target) ?? 0, parseInt(target.style.height) || 0));
    }).observe(document, { subtree: true, attributeFilter: ["style"] })`,
  });
  const report = await tab.until<any>("return posted.find((m) => m.call === 'app' && m.params?.name === 'report')");
  const tried: Record<string, string> = report.params.arguments;
  t.diagnostic(JSON.stringify(tried));
  for (const name of ["read the page", "call the page", "read the top page", "cookies", "storage", "leave the page", "popup", "eval", "fetch elsewhere", "script elsewhere"]) {
    assert.match(tried[name] ?? "missing", /^blocked/, `${name}: ${tried[name]}`);
  }
  const pageItself = "[...tallest].filter(([node]) => node.matches('iframe')).map(([, height]) => height)";
  await tab.until(`return Math.max(...${pageItself}) >= 2000`);
  await tab.run(atRest);

  const all = await tab.run<any[]>("return posted");
  assert.ok(all.some((m) => m.text === "forged"), "the test should have let it try");
  const heard = await calls(tab);
  assert.deepEqual(heard.filter((call) => call.call !== "app"), []);
  assert.deepEqual(heard.map((call) => call.call === "app" && call.method), ["tools/call"]);

  const asks = await tab.run<string[]>("return [...document.querySelectorAll('.ask-app:not([hidden])')].map((n) => n.innerText)");
  assert.equal(asks.length, 1);
  assert.match(asks[0]!, /Open https:\/\/evil\.example\/\?q=secret\?/);

  assert.deepEqual(server.leaks, []);
  assert.equal(await tab.run("return window.wasPwned ?? false"), false);
  assert.equal(await tab.run("return location.pathname"), "/conversation.html");
  const [app, shown] = await tab.run<{ ever: number; now: number }[]>("return [...document.querySelectorAll('.stage')].map((stage) => ({ ever: tallest.get(stage), now: parseInt(stage.style.height) }))");
  assert.equal(app!.ever, 640, "an app's");
  assert.equal(shown!.now, 320, "a page's that was shown");
  assert.ok(shown!.ever < 400, `it's whole until it's much taller than that: ${shown!.ever}`);
  assert.equal(await tab.run(`return Math.max(...${pageItself})`), 2000, "the page itself, behind what's cut");
});

const MOVING = `document.getAnimations().map((a) => a.animationName).filter(Boolean)`;
const NEWS = `${MOVING}.filter((name) => name !== "flash")`;

test("only a new turn, a question, its answer, a reply and what a turn made move", async () => {
  const { tab, scene } = await host.open("arriving");
  assert.deepEqual(await tab.run(`return ${NEWS}`), [], "nothing moves because a thread opened");
  let seq = scene.events.length;
  const push = (kind: object) =>
    tab.run<string[]>(`meh.hear({ tell: "append", event: ${JSON.stringify({ seq: ++seq, at_ms: NOW, ...kind })}, summary: ${JSON.stringify({ ...scene.summary, seq })} });
      await new Promise(requestAnimationFrame); await new Promise(requestAnimationFrame); return ${NEWS}`);
  await tab.run("document.documentElement.style.setProperty('--pace', '20')");
  const moves = (kind: { kind: string }) => ["asked", "turn_finished"].includes(kind.kind);
  let expected = 0;
  for (const kind of scene.then!) {
    if (moves(kind)) expected++;
    const moving = await push(kind);
    assert.equal(moving.filter((name) => name === "arrive").length, expected, JSON.stringify(kind));
    if (kind.kind === "answered") assert.equal(await tab.run("return document.querySelector('.log .asked').closest('.entry').getAnimations().length"), 1, "the answer comes in as your message");
  }
  await push({ kind: "user_message", id: "next", device: null, content: [{ type: "text", text: "Another." }] });
  assert.equal(await tab.run("return document.querySelector('.turn:last-child').getAnimations().length"), 1);
});

test("asking for less motion turns all of it off", async () => {
  const mine = await host.open("running");
  await mine.tab.run(`document.querySelector(".fold .act").click(); ${frame}`);
  assert.ok((await mine.tab.run<string[]>(`return ${MOVING}`)).includes("flash"));

  const asks = () => mine.tab.run<boolean[]>("return posted.filter((m) => m.call === 'system').map((m) => m.lessMotion)");
  assert.deepEqual(await asks(), [false]);
  await mine.tab.wantsLessMotion();
  await mine.tab.until("return posted.filter((m) => m.call === 'system').length === 2");
  assert.deepEqual(await asks(), [false, true]);
  assert.equal(await mine.tab.run("return document.querySelectorAll('.icon.is-running').length > 0"), true);
  assert.deepEqual(await mine.tab.run(`return ${MOVING}`), []);
});
