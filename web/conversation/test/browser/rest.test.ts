import assert from "node:assert/strict";
import { test } from "node:test";
import { hostForTests } from "./host.ts";
import { atRest } from "./rest.ts";

const host = hostForTests();

const LEAVES_WHEN_ASKED = `if (window !== top && !location.search) window.atRest = () => {
  location.search = "?left";
  return new Promise(() => {});
};`;

test("the page comes to rest though a frame goes elsewhere when it's asked", async () => {
  const { tab } = await host.open("finished", { before: LEAVES_WHEN_ASKED });
  await tab.untilInFrame("return document.readyState === 'complete'");
  await tab.run(atRest);
  assert.equal(await tab.inFrame("return location.search"), "?left");
});
