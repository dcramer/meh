import type { ChildProcess } from "node:child_process";
import { existsSync, rmSync } from "node:fs";
import { mkdtemp, rm } from "node:fs/promises";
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
const waitNow = (ms: number) => void Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);

export async function temporary(prefix: string) {
  const path = await mkdtemp(join(tmpdir(), prefix));
  let group: number | undefined;
  let atOnce: NodeJS.Signals = "SIGKILL";
  const stop = (signal: NodeJS.Signals) => {
    if (group !== undefined && isThere(group)) process.kill(-group, signal);
  };
  const folder = {
    path,
    usedBy(detached: ChildProcess, toStopItAtOnce: NodeJS.Signals = "SIGKILL") {
      group = detached.pid;
      atOnce = toStopItAtOnce;
    },
    async remove() {
      stop("SIGTERM");
      const end = Date.now() + 5000;
      while (group !== undefined && isThere(group) && Date.now() < end) await new Promise((resolve) => setTimeout(resolve, 20));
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
