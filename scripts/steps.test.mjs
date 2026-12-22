import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { copyFile, mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";

const SCRIPT = fileURLToPath(new URL("steps.sh", import.meta.url));
const MAINS = "threads 1 aaaaaaaa sql bbbbbbbb\nthreads 2 aaaaaaaa code tidy\n";
let folder;

before(async () => {
  folder = await mkdtemp(join(tmpdir(), "meh-steps-"));
  const git = (...asked) => execFileSync("git", ["-C", folder, "-c", "user.name=Dana", "-c", "user.email=dana@acme.dev", ...asked]);
  await mkdir(join(folder, "scripts"));
  await mkdir(join(folder, "crates/mehd/src"), { recursive: true });
  await copyFile(SCRIPT, join(folder, "scripts/steps.sh"));
  await writeFile(join(folder, "crates/mehd/src/steps.txt"), MAINS);
  git("init", "--quiet", "--initial-branch=main");
  git("add", ".");
  git("-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", "commit", "--quiet", "-m", "main");
});

after(() => rm(folder, { recursive: true }));

const checks = (input) => spawnSync("sh", [join(folder, "scripts/steps.sh")], { input, encoding: "utf8" });

test("a mehd with the database steps of main, or fewer, may be installed", () => {
  for (const steps of [MAINS, MAINS.split("\n")[0]]) {
    const { status, stderr } = checks(steps);
    assert.equal(status, 0, stderr);
  }
});

test("one with a step that main doesn't have may not, also when it changed one", () => {
  for (const other of ["threads 3 cccccccc sql dddddddd", "threads 2 aaaaaaaa code another"]) {
    const { status, stderr } = checks(`${MAINS}${other}\n`);
    assert.equal(status, 1);
    assert.ok(stderr.includes(`${other}\nPush that to main first`), stderr);
  }
});

test("one that doesn't say its steps isn't taken for one without new ones", () => {
  const { status, stderr } = checks("");
  assert.equal(status, 1);
  assert.match(stderr, /didn't say which database steps/);
});
