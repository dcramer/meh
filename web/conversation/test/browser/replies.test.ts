import assert from "node:assert/strict";
import { test } from "node:test";
import type { Call } from "../../src/proto.ts";
import { hostForTests } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

type ReplyCall = Extract<Call, { call: "replyTo" }>;

test("replying from context menu, selection, hover stamp, mobile command, and jumping back from ghost quotes", async () => {
  const { tab } = await host.open("replies");

  const structure = await tab.run<{ quoteCount: number; quotesOutsideWhat: boolean; trayReply: string }>(
    `return {
      quoteCount: document.querySelectorAll(".entry.you > button.reply-quote").length,
      quotesOutsideWhat: document.querySelectorAll(".entry.you .what .reply-quote").length === 0,
      trayReply: document.querySelector(".tray-reply")?.textContent?.trim() ?? "",
    };`,
  );
  assert.equal(structure.quoteCount, 2);
  assert.equal(structure.quotesOutsideWhat, true);
  assert.ok(structure.trayReply.includes("watch channel"), structure.trayReply);

  const replyCalls = () => tab.run<ReplyCall[]>(`return posted.filter((m) => m.call === "replyTo")`);

  await tab.run(`
    const msg = document.querySelector('[data-key="m2"] .words p');
    const rect = msg.getBoundingClientRect();
    msg.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: rect.left + 10, clientY: rect.top + 8 }));
  `);
  const menuItems = await tab.run<string[]>(`return [...document.querySelectorAll(".menu button")].map((b) => b.textContent?.trim() ?? "")`);
  assert.deepEqual(menuItems, ["Reply", "Copy message"]);
  await tab.run(`document.querySelector(".menu button").click();`);
  const afterWhole = await replyCalls();
  assert.equal(afterWhole.length, 1);
  assert.deepEqual(afterWhole[0]!.replyTo.to, { is: "message", id: "m2", seq: 4 });
  assert.equal(afterWhole[0]!.replyTo.part, undefined);
  assert.ok((afterWhole[0]!.replyTo.excerpt ?? "").includes("shared watch channel"));

  await tab.run(`
    const p = document.querySelectorAll('[data-key="m2"] .words p')[1];
    const node = p.firstChild;
    const text = node.textContent;
    const start = text.indexOf("On timeout");
    const range = document.createRange();
    range.setStart(node, start);
    range.setEnd(node, text.length);
    const sel = getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
    const rect = range.getBoundingClientRect();
    p.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 2 }));
    p.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: rect.left + 10, clientY: rect.top + 5 }));
  `);
  const selMenuItems = await tab.run<string[]>(`return [...document.querySelectorAll(".menu button")].map((b) => b.textContent?.trim() ?? "")`);
  assert.deepEqual(selMenuItems, ["Reply", "Copy", "Copy message"]);
  await tab.run(`document.querySelector(".menu button").click();`);
  const afterSel = await replyCalls();
  assert.equal(afterSel.length, 2);
  assert.deepEqual(afterSel[1]!.replyTo.to, { is: "message", id: "m2", seq: 4 });
  assert.deepEqual(afterSel[1]!.replyTo.part, { is: "selection" });
  assert.equal(afterSel[1]!.replyTo.excerpt, "On timeout, each waiter falls back to a fresh attempt.");

  await tab.run(`document.querySelector(".stamped .stamp button.reply").click();`);
  const afterStamp = await replyCalls();
  assert.equal(afterStamp.length, 3);
  assert.deepEqual(afterStamp[2]!.replyTo.to, { is: "message", id: "m2", seq: 4 });
  assert.equal(afterStamp[2]!.replyTo.part, undefined);

  await tab.run(`
    const p = document.querySelector('[data-key="m4"] .words p');
    const node = p.firstChild;
    const range = document.createRange();
    range.setStart(node, 0);
    range.setEnd(node, 10);
    const sel = getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
    meh.hear({ tell: "replyToMessage" });
  `);
  const afterMobile = await replyCalls();
  assert.equal(afterMobile.length, 4);
  assert.deepEqual(afterMobile[3]!.replyTo.to, { is: "message", id: "m4", seq: 8 });
  assert.deepEqual(afterMobile[3]!.replyTo.part, { is: "selection" });
  assert.equal(afterMobile[3]!.replyTo.excerpt, "Good catch");

  await tab.run(`
    document.querySelector('[data-key="m3"] > button.reply-quote').click();
    ${atRest}
  `);
  const marked = await tab.run<string[]>(`return [...(CSS.highlights.get("found") ?? [])].map(String);`);
  assert.ok(marked.some((s) => s.includes("On timeout")), `expected selection highlight, got ${JSON.stringify(marked)}`);

  await tab.run(`
    document.querySelector('[data-key="m5"] > button.reply-quote').click();
    ${atRest}
  `);
  assert.deepEqual(tab.errors, []);
});

test("replying to markdown and code files in full-screen Only mode and jumping back from file quotes", async () => {
  const { tab } = await host.open("replies");

  await tab.run(`
    posted.length = 0;
    meh.hear({
      tell: "only",
      thread: "t1",
      hasExpired: false,
      at: { seq: 12, index: 1 },
      block: {
        type: "resource",
        uri: "file:///report.md",
        mime: "text/markdown",
        data: { text: "# Overview\\n\\nFirst intro paragraph.\\n\\n## Trade-offs\\n\\nOption B keeps the composer simple." },
      },
    });
    ${atRest}
  `);

  await tab.run(`
    const p = [...document.querySelectorAll(".prose p")].find((el) => el.textContent.includes("Option B"));
    const rect = p.getBoundingClientRect();
    p.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: rect.left + 10, clientY: rect.top + 8 }));
  `);
  const proseMenu = await tab.run<string[]>(`return [...document.querySelectorAll(".menu button")].map((b) => b.textContent?.trim() ?? "")`);
  assert.deepEqual(proseMenu, ["Reply", "Copy"]);
  await tab.run(`document.querySelector(".menu button").click();`);

  await tab.run(`
    const p = [...document.querySelectorAll(".prose p")].find((el) => el.textContent.includes("Option B"));
    const node = p.firstChild;
    const range = document.createRange();
    range.setStart(node, 0);
    range.setEnd(node, 8);
    const sel = getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
    meh.hear({ tell: "replyToMessage" });
  `);

  await tab.run(`
    const whole = document.querySelector(".whole");
    const rect = whole.getBoundingClientRect();
    whole.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: rect.left + 2, clientY: rect.top + 2 }));
    document.querySelector(".menu button").click();
  `);

  const proseReplies = await tab.run<ReplyCall[]>(`return posted.filter((m) => m.call === "replyTo")`);
  assert.equal(proseReplies.length, 3);
  assert.deepEqual(proseReplies[0]!.replyTo.to, { is: "block", at: "12.1", name: "report.md" });
  assert.deepEqual(proseReplies[0]!.replyTo.part, { is: "prose", section: "Trade-offs", line: 7 });
  assert.equal(proseReplies[0]!.replyTo.excerpt, "Option B keeps the composer simple.");

  assert.deepEqual(proseReplies[1]!.replyTo.to, { is: "block", at: "12.1", name: "report.md" });
  assert.deepEqual(proseReplies[1]!.replyTo.part, { is: "selection", section: "Trade-offs", from: 7, to: 7 });
  assert.equal(proseReplies[1]!.replyTo.excerpt, "Option B");

  assert.deepEqual(proseReplies[2]!.replyTo.to, { is: "block", at: "12.1", name: "report.md" });
  assert.equal(proseReplies[2]!.replyTo.part, undefined);

  await tab.run(`
    posted.length = 0;
    meh.hear({
      tell: "only",
      thread: "t1",
      hasExpired: false,
      at: { seq: 0, index: 0 },
      path: "src/main.rs",
      block: {
        type: "resource",
        uri: "file:///src/main.rs",
        mime: "text/plain",
        data: { text: "fn one() {}\\nfn two() {}\\nfn three() {}\\n" },
      },
    });
    ${atRest}
  `);

  await tab.run(`
    const pre = document.querySelector("pre.code");
    const node = pre.firstChild;
    const start = node.textContent.indexOf("fn two");
    const end = node.textContent.indexOf("three()");
    const range = document.createRange();
    range.setStart(node, start);
    range.setEnd(node, end + 7);
    const sel = getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
    const rect = range.getBoundingClientRect();
    pre.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 2 }));
    pre.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: rect.left + 8, clientY: rect.top + 5 }));
    document.querySelector(".menu button").click();
  `);

  await tab.run(`
    const pre = document.querySelector("pre.code");
    const rect = pre.getBoundingClientRect();
    pre.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: rect.left + 8, clientY: rect.top + 6 }));
    document.querySelector(".menu button").click();
  `);

  const codeReplies = await tab.run<ReplyCall[]>(`return posted.filter((m) => m.call === "replyTo")`);
  assert.equal(codeReplies.length, 2);
  assert.deepEqual(codeReplies[0]!.replyTo.to, { is: "file", path: "src/main.rs", name: "main.rs" });
  assert.deepEqual(codeReplies[0]!.replyTo.part, { is: "selection", from: 2, to: 3 });
  assert.equal(codeReplies[0]!.replyTo.excerpt, "fn two() {}\nfn three()");

  assert.deepEqual(codeReplies[1]!.replyTo.to, { is: "file", path: "src/main.rs", name: "main.rs" });
  assert.deepEqual(codeReplies[1]!.replyTo.part, { is: "lines", from: 1, to: 1 });
  assert.equal(codeReplies[1]!.replyTo.excerpt, "fn one() {}");

  assert.deepEqual(tab.errors, []);
});
