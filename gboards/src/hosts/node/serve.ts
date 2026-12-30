import { mkdirSync } from "node:fs";
import { createServer as createHttpServer, type IncomingMessage, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { Account } from "../../account.ts";
import { Board } from "../../board.ts";
import type { Env } from "../../env.ts";
import type { Limit } from "../../host.ts";
import { createServer } from "../../server.ts";
import { Database } from "./database.ts";
import { readPublicFiles } from "./files.ts";
import { asRequest, send, visitorOf } from "./http.ts";
import { KeyValues } from "./key_values.ts";
import { Objects } from "./objects.ts";
import { RateLimits } from "./rate_limits.ts";
import type { NodeSettings } from "./settings.ts";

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
  const server = createServer(settings.PUBLIC_URL, { readsClientDocuments: false });
  const { protocol } = new URL(settings.PUBLIC_URL);

  async function answer(incoming: IncomingMessage, outgoing: ServerResponse) {
    const gone = new AbortController();
    outgoing.once("close", () => gone.abort());
    const file = files.get(incoming.url?.split("?")[0] ?? "");
    if (file && (incoming.method === "GET" || incoming.method === "HEAD")) {
      outgoing.writeHead(200, { ...file.headers, "Content-Length": file.body.length }).end(incoming.method === "GET" ? file.body : undefined);
      return;
    }
    const request = await asRequest(incoming, protocol, gone.signal);
    const context = { props: {}, passThroughOnException() {}, waitUntil: (work: Promise<unknown>) => void work.catch((error) => console.error("background_failed", error)) };
    const response = request instanceof Response ? request : await server.fetch(request, envOf(), context as unknown as ExecutionContext, visitorOf(incoming, isBehindProxy));
    await send(response, outgoing);
  }

  const http = createHttpServer((incoming, outgoing) => {
    answer(incoming, outgoing).catch((error) => {
      if (outgoing.destroyed) return;
      console.error("request_failed", error);
      if (outgoing.headersSent) outgoing.destroy();
      else outgoing.writeHead(500).end("Something went wrong");
    });
  });
  await new Promise<void>((resolve, reject) => {
    http.once("error", reject);
    http.listen(port, address, resolve);
  });

  let isTicking = false;
  const tick = async () => {
    if (isTicking) return;
    isTicking = true;
    try {
      for (const objects of [accounts, boards]) {
        await objects.runAlarms();
        objects.closeIdle();
      }
    } finally {
      isTicking = false;
    }
  };
  const purge = async () => {
    keyValues.forgetExpired();
    await server.purgeExpired(envOf());
  };
  const failed = (error: unknown) => console.error("upkeep_failed", error);
  const timers = [setInterval(() => tick().catch(failed), MINUTE), setInterval(() => purge().catch(failed), DAY)];
  await tick().catch(failed);
  await purge().catch(failed);

  return {
    port: (http.address() as AddressInfo).port,
    async stop() {
      timers.forEach(clearInterval);
      const closed = new Promise((resolve) => http.close(resolve));
      const force = setTimeout(() => http.closeAllConnections(), STOP_MS);
      http.closeIdleConnections();
      await closed;
      clearTimeout(force);
      accounts.close();
      boards.close();
      shared.close();
    },
  };
}
