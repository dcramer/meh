import assert from "node:assert/strict";
import { test } from "node:test";
import { hostForTests, said } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();
const PULL = ".pull-to-refresh";
const isHidden = `return document.querySelector("${PULL}").hidden`;
const scrollTop = "return document.querySelector('.scroll').scrollTop";
const scrollerTop = "return document.querySelector('.scroll').getBoundingClientRect().top";
const isCovered = `
  const parts = [...document.querySelectorAll(".scroll main > *")].map((part) => part.getBoundingClientRect());
  return Math.max(...parts.map((part) => part.bottom)) > document.querySelector("${PULL}").getBoundingClientRect().top;`;
const LOGS_TOUCHES = `
  window.touches = [];
  const box = document.querySelector(".scroll");
  for (const type of ["touchstart", "touchmove", "touchend", "touchcancel"]) {
    addEventListener(type, ({ touches: [finger], target }) => {
      const fromEnd = box.scrollHeight - box.scrollTop - box.clientHeight;
      touches.push({ type, x: finger?.clientX, y: finger?.clientY, on: target.nodeName, isInBox: box.contains(target), fromEnd });
    }, { capture: true, passive: true });
  }`;
const up = (px: number) => [[{ x: 0, y: 60 }], [{ x: 0, y: 60 - px }]] as const;

async function open(platform: "mobile" | "desktop") {
  const { tab } = await host.open("onItsOwn", { width: 390, height: 500, platform });
  await tab.isTouched();
  await tab.run(atRest);
  await tab.run(LOGS_TOUCHES);
  return tab;
}

test("pulling up past the last message refreshes until the app says it's over", async () => {
  const tab = await open("mobile");
  await tab.fingers(".scroll", [...up(180)[0]], [...up(180)[1]]);
  assert.equal((await said(tab, "refresh")).length, 1, `it asks once, after ${JSON.stringify(await tab.run("return touches"))}`);
  assert.equal(await tab.run(isHidden), false);
  await tab.run(atRest);
  assert.equal(await tab.run(isCovered), false, "the last message stays in view");
  await tab.fingers(".scroll", [...up(180)[0]], [...up(180)[1]]);
  assert.equal((await said(tab, "refresh")).length, 1, "it's refreshing already");
  await tab.run('meh.hear({ tell: "refreshed" })');
  assert.equal(await tab.run(isHidden), true);
  await tab.run(atRest);
  assert.equal(await tab.run(scrollerTop), 0);
  assert.deepEqual(tab.errors, []);
});

test("it refreshes though what's under the finger is drawn anew meanwhile", async () => {
  const tab = await open("mobile");
  await tab.run(`addEventListener("touchstart", ({ target }) => target.replaceWith(target.cloneNode(true)), { once: true })`);
  await tab.fingers(".scroll", [...up(180)[0]], [...up(180)[1]]);
  const touches = await tab.run<{ type: string; isInBox: boolean }[]>("return touches");
  assert.equal(await tab.run("return document.querySelector('.scroll').classList.contains('is-pulling')"), false);
  assert.equal((await said(tab, "refresh")).length, 1, `it asks once, after ${JSON.stringify(touches)}`);
  assert.deepEqual(tab.errors, []);
});

test("a short pull, one further up and one on a desktop refresh nothing", async () => {
  const tab = await open("mobile");
  await tab.fingers(".scroll", [...up(60)[0]], [...up(60)[1]]);
  assert.equal(await tab.run(isHidden), true);
  const end = await tab.run<number>(scrollTop);
  assert.ok(end > 250, `the scene scrolls, by ${end}`);
  await tab.run("document.querySelector('.scroll').scrollTop -= 250");
  await tab.run(atRest);
  await tab.fingers(".scroll", [...up(180)[0]], [...up(180)[1]]);
  assert.deepEqual(await said(tab, "refresh"), []);

  const desktop = await open("desktop");
  await desktop.fingers(".scroll", [...up(180)[0]], [...up(180)[1]]);
  assert.deepEqual(await said(desktop, "refresh"), []);
});
