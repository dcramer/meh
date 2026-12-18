import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const BUILD = fileURLToPath(new URL("../build.mjs", import.meta.url));

test("the pages are the same wherever they're built from and to", async (context) => {
  const folder = await mkdtemp(join(tmpdir(), "meh-pages-"));
  context.after(() => rm(folder, { recursive: true }));
  const [one, two] = [join(folder, "one"), join(folder, "two/deeper")];
  execFileSync(process.execPath, [BUILD, one], { cwd: folder });
  execFileSync(process.execPath, [BUILD, two], { cwd: import.meta.dirname });
  for (const page of ["conversation.html", "shown.html"]) {
    assert.ok((await readFile(join(one, page), "utf8")) === (await readFile(join(two, page), "utf8")), page);
  }
});
