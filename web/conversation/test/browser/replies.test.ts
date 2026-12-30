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

test("image spot right-click, Annotate drag-box with snapshot, gallery sync, and snapshot suppression in reply quotes", async () => {
  const { tab } = await host.open("replies");

  const tinyPng = await tab.run<string>(`
    const c = document.createElement("canvas");
    c.width = 160;
    c.height = 120;
    const ctx = c.getContext("2d");
    ctx.fillStyle = "#335577";
    ctx.fillRect(0, 0, 160, 120);
    ctx.fillStyle = "#eeaa44";
    ctx.fillRect(40, 30, 80, 60);
    return c.toDataURL("image/png").split(";base64,")[1];
  `);

  await tab.run(`
    posted.length = 0;
    meh.hear({
      tell: "gallery",
      thread: "t1",
      hasExpired: false,
      at: 0,
      pictures: [
        {
          at: { seq: 15, index: 0 },
          block: {
            type: "image",
            mime: "image/png",
            name: "first.png",
            data: { base64: ${JSON.stringify(tinyPng)} },
            size: { width: 160, height: 120 },
          },
        },
        {
          at: { seq: 15, index: 1 },
          block: {
            type: "image",
            mime: "image/png",
            name: "second.png",
            data: { base64: ${JSON.stringify(tinyPng)} },
            size: { width: 160, height: 120 },
          },
        },
      ],
    });
  `);
  await tab.until(`
    const img = document.querySelector(".viewer-cell:not([inert]) .pic img:not(.blur)") ?? document.querySelector(".viewer-cell:not([inert]) .pic img");
    return !!img && img.complete && img.naturalWidth > 0;
  `);

  const initialGalleryCalls = await tab.run<Array<{ at: number }>>(
    `return posted.filter((m) => m.call === "galleryAt")`,
  );
  assert.ok(initialGalleryCalls.some((m) => m.at === 0));

  const arrowLayout = await tab.run<{ prevLeft: number; nextRight: number; stageWidth: number }>(`
    const stage = document.querySelector(".viewer-stage").getBoundingClientRect();
    const prev = document.querySelector('button[aria-label="Previous image"]').getBoundingClientRect();
    const next = document.querySelector('button[aria-label="Next image"]').getBoundingClientRect();
    return { prevLeft: prev.left - stage.left, nextRight: stage.right - next.right, stageWidth: stage.width };
  `);
  assert.ok(arrowLayout.prevLeft < 2, `prev arrow should be on left edge: ${JSON.stringify(arrowLayout)}`);
  assert.ok(arrowLayout.nextRight < 2, `next arrow should be on right edge: ${JSON.stringify(arrowLayout)}`);

  await tab.run(`
    document.querySelector('button[aria-label="Annotate"]').click();
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
  `);
  const annotateAfterEsc = await tab.run<string>(
    `return document.querySelector('button[aria-label="Annotate"]').getAttribute("aria-pressed")`,
  );
  assert.equal(annotateAfterEsc, "false");

  await tab.run(`
    document.querySelector('button[aria-label="Next image"]').click();
  `);
  await tab.until(`
    const img = document.querySelector(".viewer-cell:not([inert]) .pic img:not(.blur)") ?? document.querySelector(".viewer-cell:not([inert]) .pic img");
    return posted.some((m) => m.call === "galleryAt" && m.at === 1) && !!img && img.complete && img.naturalWidth > 0;
  `);
  const afterNext = await tab.run<Array<{ at: number }>>(
    `return posted.filter((m) => m.call === "galleryAt")`,
  );
  assert.equal(afterNext.at(-1)?.at, 1);

  await tab.run(`
    posted.length = 0;
    const img = document.querySelector(".viewer-cell:not([inert]) .pic img:not(.blur)") ?? document.querySelector(".viewer-cell:not([inert]) .pic img");
    const rect = img.getBoundingClientRect();
    img.dispatchEvent(new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
      clientX: rect.left + rect.width * 0.5,
      clientY: rect.top + rect.height * 0.5,
    }));
    document.querySelector(".menu button").click();
  `);

  const spotReplies = await tab.run<ReplyCall[]>(`return posted.filter((m) => m.call === "replyTo")`);
  assert.equal(spotReplies.length, 1);
  assert.deepEqual(spotReplies[0]!.replyTo.to, { is: "block", at: "15.1", name: "second.png" });
  assert.equal(spotReplies[0]!.replyTo.part?.is, "spot");
  if (spotReplies[0]!.replyTo.part?.is === "spot") {
    assert.ok(Math.abs(spotReplies[0]!.replyTo.part.x - 5000) <= 150);
    assert.ok(Math.abs(spotReplies[0]!.replyTo.part.y - 5000) <= 150);
  }
  assert.ok(typeof spotReplies[0]!.snapshot === "string" && spotReplies[0]!.snapshot.length > 50);

  await tab.run(`
    posted.length = 0;
    const annotate = document.querySelector('button[aria-label="Annotate"]');
    annotate.click();
    const img = document.querySelector(".viewer-cell:not([inert]) .pic img:not(.blur)") ?? document.querySelector(".viewer-cell:not([inert]) .pic img");
    const rect = img.getBoundingClientRect();
    const overlay = document.querySelector(".annotate-overlay");
    overlay.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, pointerId: 1, clientX: rect.left + rect.width * 0.2, clientY: rect.top + rect.height * 0.25 }));
    overlay.dispatchEvent(new PointerEvent("pointermove", { bubbles: true, button: 0, pointerId: 1, clientX: rect.left + rect.width * 0.7, clientY: rect.top + rect.height * 0.75 }));
    overlay.dispatchEvent(new PointerEvent("pointerup", { bubbles: true, button: 0, pointerId: 1, clientX: rect.left + rect.width * 0.7, clientY: rect.top + rect.height * 0.75 }));
  `);

  const areaReplies = await tab.run<ReplyCall[]>(`return posted.filter((m) => m.call === "replyTo")`);
  assert.equal(areaReplies.length, 1);
  assert.deepEqual(areaReplies[0]!.replyTo.to, { is: "block", at: "15.1", name: "second.png" });
  assert.equal(areaReplies[0]!.replyTo.part?.is, "area");
  assert.equal(areaReplies[0]!.replyTo.has_snapshot, true);
  assert.ok(typeof areaReplies[0]!.snapshot === "string" && areaReplies[0]!.snapshot.length > 50);

  const { tab: convTab } = await host.open("replies");
  await convTab.run(`
    meh.hear({
      tell: "load",
      thread: "t-snap",
      place: null,
      sending: [],
      picturesHere: [],
      summary: {
        seq: 3,
        title: "Snapshot reply",
        profile: "p1",
        pr: null,
        away_since_ms: null,
        cut_off: null,
        is_about_to_start: false,
        asks_nothing: false,
        has_expired: false,
        goal: null,
        background: [],
        waiting: [],
      },
      events: [
        {
          seq: 1,
          at_ms: 1797300010000,
          kind: "user_message",
          id: "m-snap",
          device: "d1",
          queued: false,
          from: null,
          reply_to: {
            to: { is: "block", at: "15.1", name: "second.png" },
            part: { is: "area", x: 2000, y: 2500, width: 5000, height: 5000 },
            has_snapshot: true,
          },
          content: [
            {
              type: "image",
              mime: "image/png",
              name: "reply-snapshot.png",
              data: { base64: ${JSON.stringify(tinyPng)} },
            },
            { type: "text", text: "Brighten this area" },
          ],
        },
        {
          seq: 2,
          at_ms: 1797300010500,
          kind: "turn_started",
        },
        {
          seq: 3,
          at_ms: 1797300011000,
          kind: "user_message",
          id: "m-snap-queued",
          device: "d1",
          queued: true,
          from: null,
          reply_to: {
            to: { is: "block", at: "15.1", name: "second.png" },
            part: { is: "spot", x: 5000, y: 5000 },
            has_snapshot: true,
          },
          content: [
            {
              type: "image",
              mime: "image/png",
              name: "reply-snapshot.png",
              data: { base64: ${JSON.stringify(tinyPng)} },
            },
            { type: "text", text: "And nudge this spot" },
          ],
        },
      ],
    });
    await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  `);

  const snapRender = await convTab.run<{ hasThumb: boolean; tileCount: number; label: string; trayThumb: boolean; trayNote: string }>(`
    const entry = document.querySelector('[data-key="m-snap"]');
    return {
      hasThumb: !!entry.querySelector(".reply-quote img.reply-thumb"),
      tileCount: entry.querySelectorAll(".what .tiles .tile").length,
      label: entry.querySelector(".reply-quote span")?.textContent?.trim() ?? "",
      trayThumb: !!document.querySelector(".tray-reply img.reply-thumb"),
      trayNote: document.querySelector(".tray-note")?.textContent?.trim() ?? "",
    };
  `);
  assert.equal(snapRender.hasThumb, true);
  assert.equal(snapRender.tileCount, 0);
  assert.equal(snapRender.label, "second.png · area");
  assert.equal(snapRender.trayThumb, true);
  assert.equal(snapRender.trayNote, "");

  assert.deepEqual(tab.errors, []);
  assert.deepEqual(convTab.errors, []);
});

test("HTML frame annotate is parent-mediated, ignores forged guest posts, and 3D model picks meshes", async () => {
  const { tab: htmlTab } = await host.open("everything", { height: 2400 });

  await htmlTab.run(`
    const frame = document.querySelector(".frame:not(.viewed)");
    frame.scrollIntoView({ block: "center" });
  `);
  await htmlTab.until("return !!document.querySelector('.frame:not(.viewed) iframe')");
  await htmlTab.untilInFrame("return document.readyState === 'complete' && !!document.querySelector('h3')");

  await htmlTab.run(`posted.length = 0;`);
  await htmlTab.inFrame(`
    parent.postMessage({ jsonrpc: "2.0", id: "meh-pick-999-forged", result: { label: "Forged", tag: "div", excerpt: "evil" } }, "*");
    parent.postMessage({ call: "replyTo", replyTo: { to: { is: "file", path: "/etc/passwd" } } }, "*");
  `);
  await htmlTab.run(`await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));`);
  const forgedReplies = await htmlTab.run<ReplyCall[]>(`return posted.filter((m) => m.call === "replyTo")`);
  assert.equal(forgedReplies.length, 0);

  const headingPoint = await htmlTab.inFrame<{ x: number; y: number }>(`
    const r = document.querySelector("h3").getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  `);

  await htmlTab.run(`
    const frame = document.querySelector(".frame:not(.viewed)");
    const annotate = frame.querySelector("button.frame-annotate");
    annotate.click();
    const iframe = frame.querySelector("iframe");
    const rect = iframe.getBoundingClientRect();
    const overlay = frame.querySelector(".annotate-overlay");
    overlay.dispatchEvent(new MouseEvent("click", {
      bubbles: true,
      cancelable: true,
      clientX: rect.left + ${headingPoint.x},
      clientY: rect.top + ${headingPoint.y},
    }));
  `);
  await htmlTab.until(`return posted.some((m) => m.call === "replyTo")`);
  const htmlReplies = await htmlTab.run<ReplyCall[]>(`return posted.filter((m) => m.call === "replyTo")`);
  assert.equal(htmlReplies.length, 1);
  assert.equal(htmlReplies[0]!.replyTo.to.is, "block");
  assert.deepEqual(htmlReplies[0]!.replyTo.part, { is: "element", label: "A page the agent made", tag: "h3" });
  assert.equal(htmlReplies[0]!.replyTo.excerpt, "A page the agent made");

  const { tab: modelTab } = await host.open("boards", { height: 1600 });
  await modelTab.run(`
    posted.length = 0;
    const modelCard = [...document.querySelectorAll(".frame.viewed")].at(-1);
    modelCard.querySelector(".opens-viewer").click();
  `);
  await modelTab.until(`return [...document.querySelectorAll(".frame.viewed")].at(-1)?.classList.contains("live")`);
  await modelTab.run(`
    const modelCard = [...document.querySelectorAll(".frame.viewed")].at(-1);
    modelCard.querySelector("button.frame-annotate").click();
    const overlay = modelCard.querySelector(".annotate-overlay");
    const rect = overlay.getBoundingClientRect();
    overlay.dispatchEvent(new MouseEvent("click", {
      bubbles: true,
      cancelable: true,
      clientX: rect.left + rect.width * 0.5,
      clientY: rect.top + rect.height * 0.5,
    }));
  `);
  await modelTab.until(`return posted.some((m) => m.call === "replyTo")`);
  const modelReplies = await modelTab.run<ReplyCall[]>(`return posted.filter((m) => m.call === "replyTo")`);
  assert.equal(modelReplies.length, 1);
  assert.equal(modelReplies[0]!.replyTo.to.is, "block");
  assert.ok(
    modelReplies[0]!.replyTo.part === undefined || modelReplies[0]!.replyTo.part.is === "mesh",
    `expected mesh or whole model reply, got ${JSON.stringify(modelReplies[0]!.replyTo)}`,
  );

  assert.deepEqual(htmlTab.errors, []);
  assert.deepEqual(modelTab.errors, []);
});

test("right-clicking selected text preserves the selection in messages and markdown files", async () => {
  const { tab } = await host.open("replies");

  await tab.run(`
    posted.length = 0;
    const p = document.querySelectorAll('[data-key="m2"] .words p')[1];
    const node = p.firstChild;
    const start = node.textContent.indexOf("On timeout");
    const range = document.createRange();
    range.setStart(node, start);
    range.setEnd(node, node.textContent.length);
    const sel = getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
  `);
  await tab.rightClick('[data-key="m2"] .words p:nth-of-type(2)');
  const afterMessageRightClick = await tab.run<{ menu: string[]; selected: string }>(`
    return {
      menu: [...document.querySelectorAll(".menu:not([hidden]) button")].map((b) => b.textContent?.trim() ?? ""),
      selected: getSelection()?.toString() ?? "",
    };
  `);
  assert.deepEqual(afterMessageRightClick.menu, ["Reply", "Copy", "Copy message"]);
  assert.equal(afterMessageRightClick.selected, "On timeout, each waiter falls back to a fresh attempt.");

  await tab.run(`document.querySelector(".menu button").click();`);
  const afterReply = await tab.run<{ replies: ReplyCall[]; selected: string }>(`
    return {
      replies: posted.filter((m) => m.call === "replyTo"),
      selected: getSelection()?.toString() ?? "",
    };
  `);
  assert.equal(afterReply.replies.length, 1);
  assert.deepEqual(afterReply.replies[0]!.replyTo.part, { is: "selection" });
  assert.equal(afterReply.selected, "");

  await tab.run(`
    const p = document.querySelector('[data-key="m4"] .words p');
    const node = p.firstChild;
    const range = document.createRange();
    range.setStart(node, 0);
    range.setEnd(node, 10);
    const sel = getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
    const rect = range.getBoundingClientRect();
    p.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 2 }));
    sel.removeAllRanges();
    p.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: rect.left + 4, clientY: rect.top + 4 }));
  `);
  const restored = await tab.run<{ menu: string[]; selected: string }>(`
    return {
      menu: [...document.querySelectorAll(".menu:not([hidden]) button")].map((b) => b.textContent?.trim() ?? ""),
      selected: getSelection()?.toString() ?? "",
    };
  `);
  assert.deepEqual(restored.menu, ["Reply", "Copy", "Copy message"]);
  assert.equal(restored.selected, "Good catch");

  await tab.run(`
    posted.length = 0;
    meh.hear({
      tell: "only",
      thread: "t1",
      hasExpired: false,
      at: { seq: 0, index: 0 },
      path: "docs/notes.md",
      block: {
        type: "resource",
        uri: "file:///docs/notes.md",
        mime: "text/markdown",
        data: { text: "# Plan\\n\\nFirst paragraph.\\n\\n## Details\\n\\nSecond paragraph with [a link](https://example.com)." },
      },
    });
    ${atRest}
  `);
  await tab.run(`
    const first = [...document.querySelectorAll(".prose p")].find((el) => el.textContent.includes("First paragraph"));
    const range = document.createRange();
    range.setStart(first.firstChild, 0);
    range.setEnd(first.firstChild, 5);
    const sel = getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
  `);
  await tab.rightClick(".prose a");
  assert.equal(await tab.run(`return document.querySelectorAll(".menu:not([hidden]) button").length`), 0);

  await tab.run(`
    posted.length = 0;
    const first = [...document.querySelectorAll(".prose p")].find((el) => el.textContent.includes("First paragraph"));
    const range = document.createRange();
    range.setStart(first.firstChild, 0);
    range.setEndAfter(document.querySelector(".prose"));
    const sel = getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
  `);
  await tab.rightClick(".prose a");
  const mdRightClick = await tab.run<{ menu: string[]; selected: string }>(`
    return {
      menu: [...document.querySelectorAll(".menu:not([hidden]) button")].map((b) => b.textContent?.trim() ?? ""),
      selected: getSelection()?.toString() ?? "",
    };
  `);
  assert.deepEqual(mdRightClick.menu, ["Reply", "Copy"]);
  assert.ok(mdRightClick.selected.includes("First paragraph."), mdRightClick.selected);
  assert.ok(mdRightClick.selected.includes("Second paragraph with a link"), mdRightClick.selected);
  await tab.key("ArrowDown");
  assert.ok((await tab.run<string>(`return getSelection()?.toString() ?? ""`)).includes("Second paragraph"));
  await tab.key("ArrowUp");
  await tab.run(`document.querySelector(".menu button").click();`);
  const mdReplies = await tab.run<ReplyCall[]>(`return posted.filter((m) => m.call === "replyTo")`);
  assert.equal(mdReplies.length, 1);
  assert.deepEqual(mdReplies[0]!.replyTo.to, { is: "file", path: "docs/notes.md", name: "notes.md" });
  assert.deepEqual(mdReplies[0]!.replyTo.part, { is: "selection", section: "Plan", from: 3, to: 7 });

  assert.deepEqual(tab.errors, []);
});
