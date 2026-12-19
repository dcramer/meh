import { type ChildProcess, execFileSync } from "node:child_process";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { mkdtemp, readdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

const RETRIES = { recursive: true, force: true, maxRetries: 10, retryDelay: 200 };
const inUse = new Set<{ removeNow(): void }>();

const removeAll = () => inUse.forEach((folder) => folder.removeNow());
const stopped = (signal: NodeJS.Signals) => {
  removeAll();
  process.kill(process.pid, signal);
};

const isThere = (group: number) => {
  try {
    return process.kill(-group, 0);
  } catch {
    return false;
  }
};
const isGoing = (run: number) => {
  try {
    return process.kill(run, 0);
  } catch (error) {
    return (error as NodeJS.ErrnoException).code !== "ESRCH";
  }
};
const waitNow = (ms: number) => void Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);

const hasGone = async (group: number) => {
  const end = Date.now() + 5000;
  while (isThere(group) && Date.now() < end) await new Promise((resolve) => setTimeout(resolve, 20));
};

const WHO_USES_IT = "used-by";
const isStillItsBrowser = (id: number, path: string) => {
  try {
    return execFileSync("ps", ["-ww", "-o", "args=", "-p", `${id}`], { encoding: "utf8" }).includes(path);
  } catch {
    return false;
  }
};
const usedByIn = (path: string) => {
  try {
    return Number(readFileSync(join(path, WHO_USES_IT), "utf8"));
  } catch {
    return 0;
  }
};

async function removeWhatKilledRunsLeft(prefix: string) {
  for (const name of await readdir(tmpdir())) {
    const run = name.startsWith(prefix) && /^(\d+)-/.exec(name.slice(prefix.length));
    if (!run || isGoing(Number(run[1]))) continue;
    const path = join(tmpdir(), name);
    const browser = usedByIn(path);
    if (browser > 1 && isStillItsBrowser(browser, path) && isThere(browser)) {
      process.kill(-browser, "SIGKILL");
      await hasGone(browser);
    }
    await rm(path, RETRIES);
  }
}

export async function temporary(prefix: string) {
  await removeWhatKilledRunsLeft(prefix);
  const path = await mkdtemp(join(tmpdir(), `${prefix}${process.pid}-`));
  let group: number | undefined;
  let atOnce: NodeJS.Signals = "SIGKILL";
  const stop = (signal: NodeJS.Signals) => {
    if (group !== undefined && isThere(group)) process.kill(-group, signal);
  };
  const folder = {
    path,
    usedBy(detached: ChildProcess, toStopItAtOnce: NodeJS.Signals = "SIGKILL") {
      group = detached.pid;
      if (group !== undefined) writeFileSync(join(path, WHO_USES_IT), `${group}`);
      atOnce = toStopItAtOnce;
    },
    async remove() {
      stop("SIGTERM");
      if (group !== undefined) await hasGone(group);
      stop("SIGKILL");
      await rm(path, RETRIES);
      inUse.delete(folder);
      if (!inUse.size) listen(false);
    },
    removeNow() {
      stop(atOnce);
      for (let i = 0; i < 20 && existsSync(path); i++) {
        rmSync(path, RETRIES);
        waitNow(100);
      }
      inUse.delete(folder);
    },
  };
  if (!inUse.size) listen(true);
  inUse.add(folder);
  return folder;
}

function listen(on: boolean) {
  const change = on ? "once" : "off";
  process[change]("exit", removeAll);
  for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"] as const) process[change](signal, stopped);
}
