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
  assert.equal(afterWhole[0]!.message, "m2");
  assert.equal(afterWhole[0]!.seq, 4);
  assert.equal(afterWhole[0]!.is_selection, false);
  assert.ok(afterWhole[0]!.excerpt.includes("shared watch channel"));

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
  assert.equal(afterSel[1]!.message, "m2");
  assert.equal(afterSel[1]!.seq, 4);
  assert.equal(afterSel[1]!.is_selection, true);
  assert.equal(afterSel[1]!.excerpt, "On timeout, each waiter falls back to a fresh attempt.");

  await tab.run(`document.querySelector(".stamped .stamp button.reply").click();`);
  const afterStamp = await replyCalls();
  assert.equal(afterStamp.length, 3);
  assert.equal(afterStamp[2]!.message, "m2");
  assert.equal(afterStamp[2]!.seq, 4);
  assert.equal(afterStamp[2]!.is_selection, false);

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
  assert.equal(afterMobile[3]!.message, "m4");
  assert.equal(afterMobile[3]!.seq, 8);
  assert.equal(afterMobile[3]!.is_selection, true);
  assert.equal(afterMobile[3]!.excerpt, "Good catch");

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
