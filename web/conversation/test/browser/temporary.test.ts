import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, readdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const LAUNCH = JSON.stringify(new URL("chrome.ts", import.meta.url).href);

async function leftBehind(after: string, { signal, env = {} }: { signal?: NodeJS.Signals; env?: NodeJS.ProcessEnv } = {}) {
  const base = await mkdtemp(join(tmpdir(), "meh-left-"));
  try {
    const code = `const { launch } = await import(${LAUNCH}); const chrome = await launch(); console.log("open"); ${after}`;
    const run = spawn(process.execPath, ["--experimental-strip-types", "--no-warnings", "--input-type=module", "-e", code], {
      stdio: ["ignore", "pipe", "ignore"], env: { ...process.env, ...env, TMPDIR: base },
    });
    const left = async () => (await readdir(base)).filter((name) => !name.startsWith("node-compile-cache"));
    let sawOne = false;
    run.stdout.on("data", async () => {
      sawOne = existsSync(base) && (await left()).length === 1;
      if (signal) run.kill(signal);
    });
    await new Promise((resolve) => run.once("exit", resolve));
    return { sawOne, left: await left() };
  } finally {
    await rm(base, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  }
}

const WAIT = "await new Promise((resolve) => setTimeout(resolve, 60_000));";

test("nothing of the browser is left after it's closed", async () => {
  assert.deepEqual((await leftBehind(`await new Promise((r) => setTimeout(r, 300)); await chrome.close();`)).left, []);
});

test("nothing of the browser is left after a run is stopped", async () => {
  for (const signal of ["SIGTERM", "SIGINT"] as const) {
    assert.deepEqual(await leftBehind(WAIT, { signal }), { sawOne: true, left: [] }, signal);
  }
});

test("nothing of the browser is left after a run fails", async () => {
  assert.deepEqual((await leftBehind(`throw new Error("no");`)).left, []);
});

test("nothing of the browser is left when the browser isn't there", async () => {
  assert.deepEqual((await leftBehind("", { env: { CHROME: "/nowhere/chrome" } })).left, []);
});
