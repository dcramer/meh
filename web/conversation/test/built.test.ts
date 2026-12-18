import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
// @ts-expect-error It's plain JavaScript.
import { BEFORE_A_SHOWN_PAGE, IN_THE_APP, bundle, bundleShown } from "../build.mjs";

test("the app has this page, and not an older one", async () => {
  const { html } = await bundle();
  const older = "Run npm run build, and commit what it changes in crates/meh-app/assets";
  assert.ok(html === (await readFile(IN_THE_APP, "utf8")), older);
  assert.ok((await bundleShown()) === (await readFile(BEFORE_A_SHOWN_PAGE, "utf8")), older);
});
