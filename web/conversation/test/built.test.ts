import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
// @ts-expect-error It's plain JavaScript.
import { IN_THE_APP, bundle } from "../build.mjs";

test("the app has this page, and not an older one", async () => {
  const { html } = await bundle();
  // Not assert.equal, which would print both.
  assert.ok(html === (await readFile(IN_THE_APP, "utf8")), "Run npm run build, and commit what it changes in crates/meh-app/assets");
});
