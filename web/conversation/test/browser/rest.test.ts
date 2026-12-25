import assert from "node:assert/strict";
import { test } from "node:test";
import { hostForTests } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

const LEAVES_WHEN_ASKED = `if (window !== top && location.search !== "?left") window.atRest = () => {
  location.search = "?left";
  return new Promise(() => {});
};`;

test("the page comes to rest though a frame goes elsewhere when it's asked", async () => {
  const { tab } = await host.open("finished", { before: LEAVES_WHEN_ASKED });
  await tab.untilInFrame("return document.readyState === 'complete'");
  await tab.run(atRest);
  assert.equal(await tab.inFrame("return location.search"), "?left");
});

test("a frame that's taken away leaves no question without an answer", async () => {
  const { tab } = await host.open("finished");
  await tab.untilInFrame("return document.readyState === 'complete'");
  const asked = assert.rejects(tab.inFrame("await new Promise(() => {})"), /Session with given id not found/);
  await tab.run("document.querySelector('iframe').remove()");
  await asked;
});

test("the page comes to rest only once what it asked for is there", async () => {
  const { tab } = await host.open("finished");
  await tab.run(atRest);
  await tab.send("Network.enable");
  await tab.send("Network.emulateNetworkConditions", { offline: false, latency: 700, downloadThroughput: -1, uploadThroughput: -1 });
  assert.equal(await tab.run(`let status = 0; const asked = new XMLHttpRequest(); asked.open("GET", "/blob/one/cleared-one"); asked.onload = () => status = asked.status; asked.send(); ${atRest} return status`), 410);
  assert.equal(await tab.run(`const image = new Image(); image.src = "/blob/one/cleared-two"; document.body.append(image); let isOver = false; image.onerror = () => isOver = true; ${atRest} return isOver`), true);
  assert.equal(await tab.run(`const image = new Image(); image.src = "/blob/one/cleared-three"; let isOver = false; image.decode().catch(() => isOver = true); ${atRest} return isOver`), true, "an image that isn't on the page yet");
});

test("the page comes to rest only once it has heard that its animations are over", async () => {
  const { tab } = await host.open("noPreview");
  await tab.run(atRest);
  assert.equal(await tab.run(`let heard = 0;
    const { waitingFor } = window;
    window.waitingFor = () => {
      for (const late = performance.now() + 20; performance.now() < late;);
      return waitingFor();
    };
    for (let ms = 30; ms < 130; ms += 4) {
      document.body.animate([{ opacity: 0 }, { opacity: 1 }], ms).finished.then(() => heard++);
      ${atRest}
    }
    return heard`), 25, "also when it looks a frame late");
});
