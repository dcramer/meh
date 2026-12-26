import assert from "node:assert/strict";
import { test } from "node:test";
import type { Tab } from "./chrome.ts";
import { calls, hostForTests } from "./host.ts";

const host = hostForTests();
const NAMES = ["editGoal", "resumeGoal", "clearGoal"];

const asked = async (tab: Tab) => {
  const { call, goal, text } = ((await calls(tab)).filter(({ call }) => NAMES.includes(call)).at(-1) ?? {}) as { call?: string; goal?: string; text?: string };
  return [call, goal, text];
};
const press = (tab: Tab, words: string) =>
  tab.run(`const all = [...document.querySelectorAll(".tray button")].filter((one) => one.checkVisibility()); all.find((one) => (one.title || one.textContent) === ${JSON.stringify(words)}).click()`);
const writes = (tab: Tab, text: string) => tab.run(`document.querySelector(".tray textarea").value = ${JSON.stringify(text)}`);

for (const platform of ["desktop", "mobile"] as const) {
  const isPhone = platform === "mobile";
  const open = async (scene: "goal" | "goalStuck" | "goalPaused" | "goalMet") => {
    const opened = await host.open(scene, { platform, width: isPhone ? 360 : 1000, height: 700 });
    if (isPhone && scene !== "goalMet") await opened.tab.run(`document.querySelector(".goal").click()`);
    return opened;
  };
  const EDIT = isPhone ? "Edit" : "Edit the goal";
  const CLEAR = isPhone ? "Clear" : "Clear the goal";

  test(`a goal is edited where it's shown, on ${platform}`, async () => {
    const { tab, scene } = await open("goal");
    const id = scene.summary.goal!.id;
    await press(tab, EDIT);
    await writes(tab, "  Only the unit tests pass ");
    await press(tab, "Save");
    assert.deepEqual(await asked(tab), ["editGoal", id, "Only the unit tests pass"]);
    assert.equal(await tab.run(`return document.querySelector(".tray textarea")`), null);
    assert.deepEqual(tab.errors, []);
  });

  test(`a goal that isn't changed asks for nothing, on ${platform}`, async () => {
    const { tab } = await open("goal");
    await press(tab, EDIT);
    await press(tab, "Save");
    assert.deepEqual(await asked(tab), [undefined, undefined, undefined]);
  });

  test(`what somebody else made of a goal isn't undone by an editor that's left as it was, on ${platform}`, async () => {
    const { tab, scene } = await open("goal");
    await press(tab, EDIT);
    const goal = { ...scene.summary.goal!, text: "Someone else's" };
    await tab.run(`meh.hear({ tell: "summary", summary: ${JSON.stringify({ ...scene.summary, goal })} })`);
    await press(tab, "Save");
    assert.deepEqual(await asked(tab), [undefined, undefined, undefined]);
  });

  test(`the keyboard stays on the goal once it's edited, on ${platform}`, async () => {
    const { tab } = await open("goal");
    await tab.send("Emulation.setFocusEmulationEnabled", { enabled: true });
    const focused = () => tab.run<string>(`const at = document.activeElement; return at.title || at.textContent`);
    await press(tab, EDIT);
    await tab.run(`document.querySelector(".tray textarea").dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }))`);
    assert.equal(await focused(), EDIT);
    await press(tab, EDIT);
    await press(tab, "Save");
    if (isPhone) assert.equal(await tab.run(`return document.activeElement === document.querySelector("button.goal")`), true);
    else assert.equal(await focused(), EDIT);
  });

  test(`a goal is cleared, and gone once the thread says so, on ${platform}`, async () => {
    const { tab, scene } = await open("goal");
    await press(tab, CLEAR);
    assert.deepEqual(await asked(tab), ["clearGoal", scene.summary.goal!.id, undefined]);
    await tab.run(`meh.hear({ tell: "summary", summary: ${JSON.stringify({ ...scene.summary, goal: null })} })`);
    await tab.until(`return !document.querySelector(".goal").checkVisibility()`);
  });

  test(`only a stuck goal offers to go on, on ${platform}`, async () => {
    const working = await open("goal");
    const offers = (tab: Tab) => tab.run<boolean>(`return [...document.querySelectorAll(".tray button")].some((one) => one.textContent === "Resume" && one.checkVisibility())`);
    assert.equal(await offers(working.tab), false);
    const { tab, scene } = await open("goalStuck");
    assert.equal(await offers(tab), true);
    assert.match(await tab.run<string>(`return document.querySelector(".tray").innerText`), /Needs a Stripe test key/);
    await press(tab, "Resume");
    assert.deepEqual(await asked(tab), ["resumeGoal", scene.summary.goal!.id, undefined]);
  });

  test(`a paused goal says so, offers to go on and doesn't ask for you, on ${platform}`, async () => {
    const { tab, scene } = await open("goalPaused");
    assert.match(await tab.run<string>(`return document.querySelector(".tray").innerText`), /Paused/);
    assert.equal(await tab.run(`return document.querySelector(".goal .needs-you")`), null);
    await press(tab, "Resume");
    assert.deepEqual(await asked(tab), ["resumeGoal", scene.summary.goal!.id, undefined]);
  });

  test(`a stopped goal says when it goes on, on ${platform}`, async () => {
    const { tab, scene } = await open("goal");
    const goal = { ...scene.summary.goal!, note: "Goes on after your next message" };
    await tab.run(`meh.hear({ tell: "summary", summary: ${JSON.stringify({ ...scene.summary, goal })} })`);
    await tab.until(`return document.querySelector(".tray").innerText.includes("Goes on after your next message")`);
    assert.equal(await tab.run(`return document.querySelector(".goal .needs-you")`), null);
  });

  test(`a goal that's met leaves only its line, on ${platform}`, async () => {
    const { tab } = await open("goalMet");
    assert.equal(await tab.run(`return document.querySelector(".goal")?.checkVisibility() ?? false`), false);
    assert.match(await tab.run<string>(`return document.querySelector("main").innerText`), /Goal met\. 20 runs in a row/);
  });
}

test("an answer that begins like the command is shown as it was given", async () => {
  const { tab } = await host.open("answered", {
    edit: ({ events }) => {
      for (const event of events) if (event.kind === "answered") event.answer = "/goal All tests pass";
    },
  });
  assert.equal(await tab.run(`return document.querySelector(".sets-goal")`), null);
  assert.match(await tab.run<string>(`return document.querySelector("main").innerText`), /\/goal All tests pass/);
});
