import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, readdir, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const LAUNCH = JSON.stringify(new URL("chrome.ts", import.meta.url).href);

async function inAFolder<T>(use: (base: string) => Promise<T>): Promise<T> {
  const base = await mkdtemp(join(tmpdir(), "meh-left-"));
  try {
    return await use(base);
  } finally {
    await rm(base, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  }
}

type Ending = { signal?: NodeJS.Signals; env?: NodeJS.ProcessEnv };
const leftBehind = (after: string, ending: Ending = {}) => inAFolder((base) => leftIn(base, after, ending));

async function leftIn(base: string, after: string, { signal, env = {} }: Ending = {}) {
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
}

const WAIT = "await new Promise(() => {});";

test("nothing of the browser is left after it's closed", async () => {
  assert.deepEqual((await leftBehind(`await chrome.tab(); await chrome.close();`)).left, []);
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

const isGoing = (group: number) => {
  try {
    return process.kill(-group, 0);
  } catch {
    return false;
  }
};

test("the next run clears away what a killed one left, and leaves one that's going alone", () =>
  inAFolder(async (base) => {
    const { left: killed } = await leftIn(base, WAIT, { signal: "SIGKILL" });
    assert.equal(killed.length, 1);
    const browser = Number(await readFile(join(base, killed[0]!, "used-by"), "utf8"));
    assert.equal(isGoing(browser), true);
    const going = `meh-chrome-${process.pid}-going`;
    await mkdir(join(base, going));
    assert.deepEqual((await leftIn(base, "await chrome.close();")).left, [going]);
    assert.equal(isGoing(browser), false);
  }));
