import { mkdirSync } from "node:fs";
import { createServer as createHttpServer } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { Account } from "../../account.ts";
import { Board } from "../../board.ts";
import type { Env } from "../../env.ts";
import type { Limit } from "../../host.ts";
import { Database } from "./database.ts";
import { readPublicFiles } from "../files.ts";
import { createListener } from "../listener.ts";
import { KeyValues } from "./key_values.ts";
import { Objects } from "./objects.ts";
import { RateLimits } from "./rate_limits.ts";
import type { NodeSettings } from "../settings.ts";

const MINUTE = 60_000;
const DAY = 24 * 60 * MINUTE;
const STOP_MS = 3_000;

export async function serve({ dataFolder, address, port, isBehindProxy, ...settings }: NodeSettings, publicFolder: string, limits?: Record<Limit, number>) {
  mkdirSync(dataFolder, { recursive: true, mode: 0o700 });
  const files = readPublicFiles(publicFolder);
  const shared = new Database(join(dataFolder, "gboards.sqlite"));
  const keyValues = new KeyValues(shared);
  const rateLimits = new RateLimits(limits);
  const accounts = new Objects<Account>(dataFolder, shared, { name: "accounts", type: Account, create: (storage) => new Account(storage, envOf()) });
  const boards = new Objects<Board>(dataFolder, shared, { name: "boards", type: Board, create: (storage) => new Board(storage, envOf()) });
  const envOf = (): Env => ({
    ...settings,
    OAUTH_KV: keyValues as unknown as KVNamespace,
    OAUTH_PROVIDER: undefined!,
    accountOf: (person) => accounts.get(person),
    boardOf: (repository) => boards.get(repository),
    isWithinLimit: async (limit, caller) => rateLimits.isWithin(limit, caller),
  });
  const { listen, purgeExpired } = createListener(settings, envOf, { isBehindProxy, files });
  const http = createHttpServer((incoming, outgoing) => void listen(incoming, outgoing));
  await new Promise<void>((resolve, reject) => {
    http.once("error", reject);
    http.listen(port, address, resolve);
  });

  let ticking: Promise<void> | undefined;
  const runDue = async () => {
    for (const objects of [accounts, boards]) {
      await objects.runAlarms();
      objects.closeIdle();
    }
  };
  const tick = () => (ticking ??= runDue().finally(() => (ticking = undefined)));
  const purge = async () => {
    keyValues.forgetExpired();
    await purgeExpired();
  };
  const failed = (error: unknown) => console.error("upkeep_failed", error);
  const timers = [setInterval(() => tick().catch(failed), MINUTE), setInterval(() => purge().catch(failed), DAY)];
  await tick().catch(failed);
  await purge().catch(failed);

  const close = async () => {
    timers.forEach(clearInterval);
    const closed = new Promise((resolve) => http.close(resolve));
    const force = setTimeout(() => http.closeAllConnections(), STOP_MS);
    http.closeIdleConnections();
    await closed;
    clearTimeout(force);
    await ticking?.catch(failed);
    accounts.close();
    boards.close();
    shared.close();
  };
  let closing: Promise<void> | undefined;

  return { port: (http.address() as AddressInfo).port, stop: () => (closing ??= close()) };
}
