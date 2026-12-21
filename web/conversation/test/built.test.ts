import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { SHOWN, bundleShown } from "../build.mjs";

const BUILD = fileURLToPath(new URL("../build.mjs", import.meta.url));

test("the page is the same wherever it's built from and to", async (context) => {
  const folder = await mkdtemp(join(tmpdir(), "meh-pages-"));
  context.after(() => rm(folder, { recursive: true }));
  const [one, two] = [join(folder, "one"), join(folder, "two/deeper")];
  execFileSync(process.execPath, [BUILD, one], { cwd: folder });
  execFileSync(process.execPath, [BUILD, two], { cwd: import.meta.dirname });
  const page = "conversation.html";
  assert.ok((await readFile(join(one, page), "utf8")) === (await readFile(join(two, page), "utf8")));
});

test("what goes before a shown page is up to date", async () => {
  assert.ok((await readFile(SHOWN, "utf8")) === (await bundleShown()), "crates/meh-pages/shown.html is out of date. ./dev types writes it");
});
