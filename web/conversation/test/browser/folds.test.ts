import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { many } from "../../dev/script.ts";
import type { Tab } from "./chrome.ts";
import { frame, start } from "./host.ts";

let host: Awaited<ReturnType<typeof start>>;
before(async () => void (host = await start()));
after(() => host.close());

const folds = (tab: Tab) => tab.run<[string, string, boolean][]>(`
  return [...document.querySelectorAll(".details")].map((fold) => [
    fold.firstElementChild.textContent, fold.firstElementChild.getAttribute("aria-expanded"), fold.lastElementChild.getClientRects().length > 0,
  ])`);
const click = (tab: Tab, at: number) => tab.run(`document.querySelectorAll(".details > button")[${at}].click(); ${frame}`);

test("details start closed, and open where they are", async () => {
  const { tab } = await host.open("folded");
  const [log, logged] = ["Second build: full output", "What parakeet logged"];
  assert.deepEqual(await folds(tab), [[log, "false", false], [logged, "false", false]]);
  assert.doesNotMatch(await tab.run("return document.querySelector('.agent').innerText"), /details|summary|measured twice|&rarr;/);
  const top = "return document.querySelector('.details > button').getBoundingClientRect().top";
  const before = await tab.run(top);
  await click(tab, 0);
  assert.deepEqual(await folds(tab), [[log, "true", true], [logged, "false", false]]);
  assert.equal(await tab.run(top), before);
  await click(tab, 1);
  assert.deepEqual(await folds(tab), [[log, "true", true], [logged, "true", true]]);
  await click(tab, 0);
  assert.deepEqual(await folds(tab), [[log, "false", false], [logged, "true", false]]);
  assert.deepEqual(tab.errors, []);
});

test("details stay open when you scroll away and back", async () => {
  const { tab } = await host.open("folded", {
    height: 500,
    edit: (scene) => {
      const more = many(20, Date.now()).events.map((event) => ({ ...event, seq: event.seq + scene.events.length }));
      scene.events.push(...more);
      scene.summary.seq = scene.events.length;
    },
  });
  const scrollTo = (top: string) => tab.run(`document.querySelector(".scroll").scrollTop = ${top}`);
  const isDrawn = (is: boolean) => tab.until(`return !!document.querySelector(".details") === ${is}`);
  await scrollTo("0");
  await isDrawn(true);
  await click(tab, 0);
  await tab.run("document.activeElement.blur()");
  await scrollTo("1e9");
  await isDrawn(false);
  await scrollTo("0");
  await isDrawn(true);
  assert.deepEqual((await folds(tab)).map(([, isOpen]) => isOpen), ["true", "false"]);
  assert.deepEqual(tab.errors, []);
});
