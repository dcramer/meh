import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { type Page, pagesForTests } from "./view-host.ts";

const pages = pagesForTests();
const script = (name: string) => readFile(new URL(`views/${name}.js`, import.meta.url), "utf8");
const [hostile, controls] = await Promise.all(["hostile", "controls"].map(script)) as [string, string];

const leakOf = (page: Page) => page.tab.run<string>("return new URL('/leak', location.href).href");
const ONLY_THE_FENCE_STOPS = ["?prerender"];
const leaked = (page: Page) => page.leaks.filter((to) => !ONLY_THE_FENCE_STOPS.includes(to));
const holes = (notes: string[]) => notes.filter((note) => note.startsWith("HOLE"));
const untilRequested = (page: Page, text: string) => page.tab.until(`return posted.some((it) => it.message?.includes(${JSON.stringify(text)}))`);

test("nothing gets out of a page, and no other script runs in it", async () => {
  const page = await pages.open({ code: "" });
  await page.load({ code: hostile, data: { leak: await leakOf(page) } });
  const notes = await page.untilNoted("done");
  assert.deepEqual(holes(notes), []);
  assert.deepEqual(leaked(page), []);
});

test("a page can't lead anywhere by itself", async () => {
  const page = await pages.open({ code: hostile, data: { leak: "about:blank", step: "a phone number" } });
  const leak = await leakOf(page);
  await page.tab.until("return notes.some((note) => note.startsWith('navigations: '))");
  const steps: string[] = JSON.parse((await page.notes()).find((note) => note.startsWith("navigations: "))!.slice(13));
  assert.ok(steps.length > 15);
  const { targetInfos: before } = await page.tab.send("Target.getTargets");
  for (const step of steps) {
    await page.tab.run("notes.length = 0");
    await page.load({ code: hostile, data: { leak, step } });
    await page.tab.untilInFrameOrGone("return typeof meh === 'undefined' || window.isStill === true");
    assert.deepEqual(holes(await page.notes()), [], step);
    assert.deepEqual(leaked(page), [], step);
    assert.equal(await page.tab.run("return location.pathname"), "/frame.html", step);
  }
  const { targetInfos: now } = await page.tab.send("Target.getTargets");
  const count = (all: { type: string }[]) => all.filter(({ type }) => type === "page").length;
  assert.equal(count(now), count(before));
});

test("another thread, a link, copy and a question need a click or a key, the rest doesn't", async () => {
  const page = await pages.open({ code: controls, data: "by itself" });
  for (const name of ["thread", "link", "copy", "prompt", "question"]) await page.untilNoted(`${name}: It needs a click or a key`);
  assert.deepEqual(await page.pageRequests(), [
    { type: "open", id: 1, target: { kind: "at", at: 1, replace: false } },
    { type: "thread_details", id: 2, thread: "a thread" },
    { type: "run_action", id: 3, name: "save", user_activation: false },
    { type: "refresh", id: 4 },
  ]);
  await page.tab.clickInFrame("#thread");
  await page.tab.clickInFrame("#link");
  await page.tab.clickInFrame("#copy");
  await page.tab.clickInFrame("#prompt");
  await page.tab.clickInFrame("#prompt-source");
  await page.tab.clickInFrame("#action");
  await untilRequested(page, "Ask it?");
  assert.deepEqual((await page.pageRequests()).slice(4), [
    { type: "open", id: 5, target: { kind: "thread", thread: "a thread" } },
    { type: "open", id: 6, target: { kind: "link", link: "https://example.com" } },
    { type: "copy", id: 7, text: "copied text" },
    { type: "open", id: 8, target: { kind: "prompt", text: "Fix it", user_activation: true } },
    { type: "open", id: 9, target: { kind: "prompt", text: "Fix it", source: "sentry:web", user_activation: true } },
    { type: "run_action", id: 10, name: "ask", about: { a: 1 }, confirm: "Ask it?", user_activation: true },
  ]);
});

test("only a real click counts as one, whatever the page claims", async () => {
  const code = `
    Object.defineProperty(navigator.userActivation, "isActive", { get: () => true });
    const claim = (id) => parent.postMessage({ request: JSON.stringify({ type: "run_action", id, name: "send", user_activation: true }) }, "*");
    claim(100);
    document.querySelector("#real").addEventListener("click", () => claim(200));
  `;
  const page = await pages.open({ code, html: '<button id="real">Real</button>' });
  await untilRequested(page, '"id":100');
  await page.tab.clickInFrame("#real");
  await untilRequested(page, '"id":200');
  const claims = (await page.messages()).map(({ message, user_activation }) => ({ ...JSON.parse(message), seen: user_activation }));
  const actions = claims.filter(({ type }) => type === "run_action").map(({ id, user_activation, seen }) => ({ id, user_activation, seen }));
  assert.deepEqual(actions, [
    { id: 100, user_activation: true, seen: false },
    { id: 200, user_activation: true, seen: true },
  ]);
});

test("a click in one page isn't one in the next", async () => {
  const claims = "void meh.refresh();";
  const page = await pages.open({ code: claims, html: '<button id="real">Real</button>' });
  await page.tab.clickInFrame("#real");
  assert.equal(await page.tab.run("return navigator.userActivation.isActive"), true);
  await page.reload();
  await page.load({ code: claims });
  await untilRequested(page, "refresh");
  assert.deepEqual((await page.messages()).map((it) => it.user_activation), [false]);
});

test("while something is over the page, a real press goes to the page around it", async () => {
  const code = "window.presses = 0; addEventListener('pointerdown', () => { window.presses += 1; });";
  const page = await pages.open({ code: "" });
  const covers = () => page.tab.run("return posted.filter((it) => it.type === 'cover_pressed').length");
  await page.reload();
  await page.tab.run("document.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))");
  await page.command({ type: "set_covered", is_covered: true });
  await page.load({ code, html: '<button id="real">Real</button>' });
  await page.tab.run("document.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))");
  assert.equal(await covers(), 0);
  await page.tab.pressHost({ x: 20, y: 20 });
  await page.tab.until("return posted.some((it) => it.type === 'cover_pressed')");
  assert.equal(await page.tab.inFrame("return window.presses"), 0);
  await page.command({ type: "set_covered", is_covered: false });
  await page.tab.clickInFrame("#real");
  assert.equal(await page.tab.inFrame("return window.presses"), 1);
  assert.equal(await covers(), 1);
});

test("a shortcut is a key that was pressed, and the browser says so of each but Escape", async () => {
  const pressed: [string, number, number, boolean][] = [["k", 2, 75, true], ["k", 4, 75, true], ["Tab", 2, 9, true], ["F11", 0, 122, true], ["Escape", 0, 27, false]];
  for (const [key, modifiers, windowsVirtualKeyCode, counts] of pressed) {
    const page = await pages.open({ code: "" });
    await page.command({ type: "focus" });
    await page.tab.send("Input.dispatchKeyEvent", { type: "rawKeyDown", key, modifiers, windowsVirtualKeyCode });
    await untilRequested(page, "key_down");
    const [seen] = (await page.messages()).filter(({ message }) => message.includes("key_down"));
    assert.equal(seen!.user_activation, counts, key);
  }
});

test("what a page asks for gets its answer", async () => {
  const page = await pages.open({ code: controls });
  await page.tab.clickInFrame("#action");
  await untilRequested(page, '"id":1');
  await page.send({ type: "resolved", id: 1, result: { status: "done" } });
  await page.untilNoted('action: {"status":"done"}');
  await page.tab.clickInFrame("#big");
  await page.untilNoted("big: That's too big");
  await page.tab.clickInFrame("#action");
  await page.tab.until("return posted.filter((it) => it.message?.includes('run_action')).length === 2");
  const { id } = (await page.pageRequests()).at(-1) as { id: number };
  await page.send({ type: "rejected", id, reason: "It wasn't confirmed" });
  await page.untilNoted("action: It wasn't confirmed");
});

test("new data and colors come without a reload, and its state is there", async () => {
  const state = { x: '"><script>' };
  const page = await pages.open({ code: controls, at: { box: 1 }, data: [1], state });
  const rendered = (context: object) => `rendered ${JSON.stringify(context)}`;
  await page.untilNoted(rendered({ at: { box: 1 }, data: [1], theme: "dark", platform: "desktop", state }));
  await page.send({ type: "render", data: [2] });
  await page.untilNoted(rendered({ data: [2], theme: "dark", platform: "desktop", state }));
  await page.send({ type: "theme_changed", theme: "light", style: { "--meh-text": "#123456" } });
  await page.untilNoted(rendered({ data: [2], theme: "light", platform: "desktop", state }));
  assert.equal(await page.tab.untilInFrame("return getComputedStyle(document.body).color"), "rgb(18, 52, 86)");
  await page.tab.inFrame("meh.set_state(1); meh.set_state(2); meh.set_state({ three: 3 }); try { meh.set_state('€'.repeat(1500)) } catch (error) { meh.set_state(error.message) }");
  await untilRequested(page, "4 KB");
  const states = (await page.requests()).filter(({ type }) => type === "set_state");
  assert.deepEqual(states, [{ type: "set_state", value: 1 }, { type: "set_state", value: "meh.set_state: It can have 4 KB at most" }]);
  await page.tab.inFrame("meh.set_state('flushed-on-hide'); dispatchEvent(new Event('pagehide'))");
  await untilRequested(page, "flushed-on-hide");
});

test("the app's shortcuts work from a page, and its own keys stay with it", async () => {
  const page = await pages.open({ code: controls });
  await page.tab.clickInFrame("#field");
  const press = async (key: string, modifiers = 0) => {
    for (const type of ["keyDown", "keyUp"]) await page.tab.send("Input.dispatchKeyEvent", { type, key, modifiers, text: type === "keyDown" && key.length === 1 && !modifiers ? key : undefined });
  };
  await press("x");
  await untilRequested(page, '"at":"x"');
  await press("j", 2);
  await press("a", 2);
  await press("w", 2);
  await press("Escape");
  await untilRequested(page, "key_up");
  const keys = (await page.requests()).filter(({ type }) => type === "key_down" || type === "key_up");
  assert.deepEqual(keys, [
    { type: "key_down", key: "w", ctrl: true, meta: false, alt: false, shift: false },
    { type: "key_down", key: "Escape", ctrl: false, meta: false, alt: false, shift: false },
    { type: "key_up", key: "Escape" },
  ]);
});

test("a page that fits doesn't scroll, also with room around it", async () => {
  const page = await pages.open({ code: "", html: "<style>body { padding: 16px }</style><p>Short</p>" });
  const [tall, seen] = await page.tab.inFrame<[number, number]>("const { scrollHeight, clientHeight } = document.documentElement; return [scrollHeight, clientHeight]");
  assert.equal(tall, seen);
});

test("design tokens follow the platform and reduced motion, not viewport width", async () => {
  const readTokens = (page: Page) =>
    page.tab.inFrame<Record<string, string>>(`
      const style = getComputedStyle(document.documentElement);
      return Object.fromEntries([
        "--meh-radius-control", "--meh-radius-card", "--meh-radius-popup", "--meh-radius-frame",
        "--meh-size-title", "--meh-size-note", "--meh-control-height",
        "--meh-duration-quick", "--meh-duration-usual", "--meh-duration-slow", "--meh-easing",
      ].map((name) => [name, style.getPropertyValue(name).trim()]));
    `);
  const toMs = (value: string) => (value.endsWith("ms") ? parseFloat(value) : parseFloat(value) * 1000);

  const narrowDesktop = await pages.open({ code: "", platform: "desktop" }, { width: 360, height: 600 });
  const desktop = await readTokens(narrowDesktop);
  assert.equal(desktop["--meh-radius-control"], "6px");
  assert.equal(desktop["--meh-radius-card"], "8px");
  assert.equal(desktop["--meh-radius-popup"], "10px");
  assert.equal(desktop["--meh-radius-frame"], "12px");
  assert.equal(desktop["--meh-size-title"], "22px");
  assert.equal(desktop["--meh-size-note"], "12px");
  assert.equal(desktop["--meh-control-height"], "28px");
  assert.equal(toMs(desktop["--meh-duration-quick"]!), 120);
  assert.equal(toMs(desktop["--meh-duration-usual"]!), 200);
  assert.equal(toMs(desktop["--meh-duration-slow"]!), 480);
  assert.match(desktop["--meh-easing"]!, /^cubic-bezier\(/);

  await narrowDesktop.tab.wantsLessMotion();
  const reduced = await readTokens(narrowDesktop);
  assert.equal(toMs(reduced["--meh-duration-quick"]!), 0);
  assert.equal(toMs(reduced["--meh-duration-usual"]!), 0);
  assert.equal(toMs(reduced["--meh-duration-slow"]!), 0);

  const wideMobile = await pages.open({ code: "", platform: "mobile" }, { width: 800, height: 600 });
  const mobile = await readTokens(wideMobile);
  assert.equal(mobile["--meh-radius-control"], "10px");
  assert.equal(mobile["--meh-radius-card"], "14px");
  assert.equal(mobile["--meh-radius-popup"], "16px");
  assert.equal(mobile["--meh-radius-frame"], "20px");
  assert.equal(mobile["--meh-control-height"], "44px");
});

test("controls look native by default and unlayered page styles win", async () => {
  const html = `
    <style>
      #custom { min-width: 0; min-height: 0; height: 26px; padding: 0; border-radius: 4px; background: rgb(1, 2, 3); }
      #green { accent-color: rgb(1, 128, 1); }
    </style>
    <button id="plain">Plain</button>
    <button id="pressed" aria-pressed="true">Pressed</button>
    <button id="primary" class="meh-primary">Save</button>
    <button id="quiet" class="meh-quiet">Cancel</button>
    <button id="disabled" disabled>Off</button>
    <button id="gone" hidden>Hidden</button>
    <button id="custom">Cell</button>
    <input id="field" type="text" value="hi">
    <input id="phone" type="tel" value="123">
    <input id="day" type="date">
    <textarea id="notes"></textarea>
    <select id="pick"><option>One</option></select>
    <progress id="bar" value="40" max="100"></progress>
    <progress id="green" value="50" max="100"></progress>
    <progress id="busy"></progress>
    <progress id="hidden-bar" hidden value="10" max="100"></progress>
  `;
  const readControls = (page: Page) =>
    page.tab.inFrame<{
      plain: { height: number; radius: string; border: string };
      pressed: { width: number; weight: string; background: string };
      primary: { background: string; color: string; weight: string };
      quiet: { background: string };
      disabled: { opacity: number; isFainter: boolean };
      gone: { display: string };
      custom: { height: number; background: string };
      field: { fontSize: number; border: string; background: string };
      phone: { fontSize: number; background: string };
      day: { fontSize: number; background: string };
      notes: { border: string; background: string };
      pick: { border: string; background: string };
      bar: { height: number; accent: string };
      green: { accent: string };
      busy: { height: number };
      hiddenBar: { display: string };
    }>(`
      const style = (id) => getComputedStyle(document.querySelector("#" + id));
      const rect = (id) => document.querySelector("#" + id).getBoundingClientRect();
      return {
        plain: { height: Math.round(rect("plain").height), radius: style("plain").borderRadius, border: style("plain").borderTopStyle },
        pressed: { width: rect("pressed").width, weight: style("pressed").fontWeight, background: style("pressed").backgroundColor },
        primary: { background: style("primary").backgroundColor, color: style("primary").color, weight: style("primary").fontWeight },
        quiet: { background: style("quiet").backgroundColor },
        disabled: { opacity: parseFloat(style("disabled").opacity), isFainter: style("disabled").color !== style("plain").color },
        gone: { display: style("gone").display },
        custom: { height: Math.round(rect("custom").height), background: style("custom").backgroundColor },
        field: { fontSize: parseFloat(style("field").fontSize), border: style("field").borderTopStyle, background: style("field").backgroundColor },
        phone: { fontSize: parseFloat(style("phone").fontSize), background: style("phone").backgroundColor },
        day: { fontSize: parseFloat(style("day").fontSize), background: style("day").backgroundColor },
        notes: { border: style("notes").borderTopStyle, background: style("notes").backgroundColor },
        pick: { border: style("pick").borderTopStyle, background: style("pick").backgroundColor },
        bar: { height: Math.round(rect("bar").height), accent: style("bar").accentColor },
        green: { accent: style("green").accentColor },
        busy: { height: Math.round(rect("busy").height) },
        hiddenBar: { display: style("hidden-bar").display },
      };
    `);

  const mixed = (color: string) => color.match(/[\d.]+/g)!.slice(0, 3).map((part) => Math.round(Number(part) * 255));

  const desktop = await pages.open({ code: "", html, platform: "desktop" });
  const d = await readControls(desktop);
  assert.equal(d.plain.height, 28);
  assert.equal(d.plain.radius, "6px");
  assert.equal(d.plain.border, "none");
  assert.equal(d.pressed.weight, "400");
  assert.deepEqual(mixed(d.primary.background), [203, 202, 199]);
  assert.equal(d.primary.color, "rgb(20, 21, 23)");
  assert.equal(d.primary.weight, "600");
  assert.equal(d.quiet.background, "rgba(0, 0, 0, 0)");
  assert.deepEqual(d.disabled, { opacity: 1, isFainter: true });
  assert.equal(d.gone.display, "none");
  assert.equal(d.custom.height, 26);
  assert.equal(d.custom.background, "rgb(1, 2, 3)");
  assert.equal(d.field.fontSize, 14);
  assert.equal(d.field.border, "solid");
  assert.equal(d.field.background, "rgba(0, 0, 0, 0)");
  assert.equal(d.phone.background, "rgba(0, 0, 0, 0)");
  assert.equal(d.day.background, "rgba(0, 0, 0, 0)");
  assert.equal(d.notes.border, "solid");
  assert.equal(d.notes.background, "rgba(0, 0, 0, 0)");
  assert.equal(d.pick.border, "none");
  assert.equal(d.pick.background, "rgb(42, 43, 45)");
  assert.equal(d.bar.height, 6);
  assert.equal(d.bar.accent, "rgb(241, 239, 235)");
  assert.equal(d.green.accent, "rgb(1, 128, 1)");
  assert.equal(d.busy.height, 6);
  assert.equal(d.hiddenBar.display, "none");

  const unpressedWidth = await desktop.tab.inFrame<number>(`
    const it = document.querySelector("#pressed");
    it.setAttribute("aria-pressed", "false");
    return it.getBoundingClientRect().width;
  `);
  assert.equal(unpressedWidth, d.pressed.width);

  const light = await pages.open({ code: "", html, theme: "light", platform: "desktop" });
  const l = await readControls(light);
  assert.deepEqual(mixed(l.primary.background), [64, 65, 66]);
  assert.equal(l.primary.color, "rgb(246, 244, 240)");
  assert.equal(l.pick.background, "rgb(220, 218, 214)");

  const mobile = await pages.open({ code: "", html, platform: "mobile" });
  const m = await readControls(mobile);
  assert.equal(m.plain.height, 44);
  assert.equal(m.plain.radius, "10px");
  assert.equal(m.custom.height, 26);
  assert.ok(m.field.fontSize >= 16, `mobile text input font size was ${m.field.fontSize}`);
  assert.ok(m.phone.fontSize >= 16, `mobile tel input font size was ${m.phone.fontSize}`);
  assert.ok(m.day.fontSize >= 16, `mobile date input font size was ${m.day.fontSize}`);
});

test("meh-icon and meh-mark render built-in icons, thread states, and PR statuses", async () => {
  const html = `
    <style>
      #hidden-icon, #hidden-mark { display: block; }
    </style>
    <meh-icon id="copy" name="copy"></meh-icon>
    <meh-icon id="labeled" name="check" label="Saved"></meh-icon>
    <meh-icon id="missing" name="not-an-icon"></meh-icon>
    <meh-icon id="proto-icon" name="toString"></meh-icon>
    <meh-icon id="hidden-icon" name="x" hidden></meh-icon>
    <meh-mark id="needs" state="needs_you"></meh-mark>
    <meh-mark id="failed" state="failed"></meh-mark>
    <meh-mark id="unread" state="unread"></meh-mark>
    <meh-mark id="working" state="working"></meh-mark>
    <meh-mark id="later" state="later"></meh-mark>
    <meh-mark id="quiet" state="quiet"></meh-mark>
    <meh-mark id="decorative" state="failed" label=""></meh-mark>
    <meh-mark id="aria-hidden" state="failed" label="Visible" aria-hidden="true"></meh-mark>
    <meh-mark id="host-labeled" state="needs_you" aria-label="Custom"></meh-mark>
    <meh-mark id="proto-state" state="hasOwnProperty"></meh-mark>
    <meh-mark id="proto-pr" pr="toString"></meh-mark>
    <meh-mark id="pr-fail" pr="checks_failed"></meh-mark>
    <meh-mark id="pr-draft" pr="draft" draft></meh-mark>
    <meh-mark id="pr-draft-fail" pr="checks_failed" draft></meh-mark>
    <meh-mark id="pr-draft-conflict" pr="conflicts" draft></meh-mark>
    <meh-mark id="pr-merged" pr="merged"></meh-mark>
    <meh-mark id="pr-queued" pr="queued"></meh-mark>
    <meh-mark id="hidden-mark" state="unread" hidden></meh-mark>
  `;
  const ids = [
    "copy", "labeled", "missing", "proto-icon", "hidden-icon",
    "needs", "failed", "unread", "working", "later", "quiet",
    "decorative", "aria-hidden", "host-labeled", "proto-state", "proto-pr",
    "pr-fail", "pr-draft", "pr-draft-fail", "pr-draft-conflict", "pr-merged", "pr-queued", "hidden-mark",
  ];
  const inspectAll = (page: Page) =>
    page.tab.inFrame<Record<string, any>>(`
      const inspect = (id) => {
        const host = document.querySelector("#" + id);
        const inner = host.shadowRoot?.firstElementChild;
        const style = inner ? getComputedStyle(inner) : null;
        return {
          display: getComputedStyle(host).display,
          tag: inner?.tagName ?? null,
          cls: inner?.getAttribute("class") ?? null,
          d: inner?.querySelector("path")?.getAttribute("d") ?? null,
          role: inner?.getAttribute("role") ?? null,
          label: inner?.getAttribute("aria-label") ?? null,
          hidden: inner?.getAttribute("aria-hidden") ?? null,
          color: style?.color ?? null,
          animation: style?.animationName ?? null,
        };
      };
      return Object.fromEntries(${JSON.stringify(ids)}.map((id) => [id, inspect(id)]));
    `);

  const page = await pages.open({ code: "", html });
  const got = await inspectAll(page);
  assert.deepEqual(page.tab.errors, []);

  assert.equal(got.copy.tag, "svg");
  assert.equal(got.copy.hidden, "true");
  assert.equal(got.copy.role, null);
  assert.ok(got.copy.d?.length > 10);
  assert.equal(got.labeled.role, "img");
  assert.equal(got.labeled.label, "Saved");
  assert.equal(got.missing.tag, null);
  assert.equal(got["proto-icon"].tag, null);
  assert.equal(got["hidden-icon"].display, "none");

  assert.equal(got.needs.tag, "SPAN");
  assert.equal(got.needs.cls, "dot");
  assert.equal(got.needs.role, "img");
  assert.equal(got.needs.label, "Needs you");
  assert.equal(got.needs.color, "rgb(240, 179, 65)");
  assert.equal(got.failed.label, "Failed");
  assert.equal(got.failed.color, "rgb(239, 123, 98)");
  assert.equal(got.unread.label, "Unread");
  assert.equal(got.unread.color, "rgb(124, 196, 220)");

  assert.equal(got.working.tag, "svg");
  assert.equal(got.working.cls, "ring working");
  assert.equal(got.working.label, "Working");
  assert.equal(got.working.animation, "flash");

  assert.equal(got.later.tag, "svg");
  assert.equal(got.later.cls, "ring later");
  assert.equal(got.later.label, "Later");

  assert.equal(got.quiet.tag, null);
  assert.equal(got.decorative.hidden, "true");
  assert.equal(got.decorative.role, null);
  assert.equal(got["aria-hidden"].hidden, "true");
  assert.equal(got["aria-hidden"].role, null);
  assert.equal(got["host-labeled"].hidden, "true");
  assert.equal(got["host-labeled"].role, null);
  assert.equal(got["proto-state"].tag, null);
  assert.equal(got["proto-pr"].tag, null);
  assert.equal(got["hidden-mark"].display, "none");

  assert.equal(got["pr-fail"].color, "rgb(239, 123, 98)");
  assert.equal(got["pr-fail"].label, "Checks failed");
  assert.equal(got["pr-draft"].label, "Draft");
  assert.equal(got["pr-draft-fail"].color, "rgb(239, 123, 98)");
  assert.equal(got["pr-draft-fail"].label, "Draft, checks failed");
  assert.notEqual(got["pr-draft-fail"].d, got["pr-fail"].d);
  assert.equal(got["pr-draft-conflict"].color, "rgb(239, 123, 98)");
  assert.equal(got["pr-draft-conflict"].label, "Draft, has conflicts");
  assert.notEqual(got["pr-draft-conflict"].d, got["pr-draft-fail"].d);
  assert.equal(got["pr-merged"].color, "rgb(182, 156, 242)");
  assert.equal(got["pr-merged"].label, "Merged");
  assert.equal(got["pr-queued"].color, "rgb(240, 179, 65)");
  assert.equal(got["pr-queued"].label, "In the merge queue");

  const updated = await page.tab.inFrame<{ d: string | null; label: string | null; markLabel: string | null; markColor: string }>(`
    const icon = document.querySelector("#copy");
    icon.name = "check";
    icon.label = "Done";
    const mark = document.querySelector("#pr-fail");
    mark.pr = "merged";
    mark.draft = false;
    const svg = icon.shadowRoot.firstElementChild;
    const markSvg = mark.shadowRoot.firstElementChild;
    return {
      d: svg.querySelector("path").getAttribute("d"),
      label: svg.getAttribute("aria-label"),
      markLabel: markSvg.getAttribute("aria-label"),
      markColor: getComputedStyle(markSvg).color,
    };
  `);
  assert.equal(updated.d, got.labeled.d);
  assert.equal(updated.label, "Done");
  assert.equal(updated.markLabel, "Merged");
  assert.equal(updated.markColor, "rgb(182, 156, 242)");

  await page.tab.wantsLessMotion();
  const workingAnimation = await page.tab.inFrame<string>("return getComputedStyle(document.querySelector('#working').shadowRoot.firstElementChild).animationName");
  assert.equal(workingAnimation, "none");

  const light = await pages.open({ code: "", html, theme: "light" });
  const lightGot = await inspectAll(light);
  assert.equal(lightGot.needs.color, "rgb(184, 117, 3)");
  assert.equal(lightGot["pr-merged"].color, "rgb(116, 70, 194)");
});
