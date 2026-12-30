import { timingSafeEqual } from "node:crypto";
import { Account } from "../../account.ts";
import { Board } from "../../board.ts";
import type { Env, Settings } from "../../env.ts";
import type { Limit } from "../../host.ts";
import type { PublicFiles } from "../node/files.ts";
import { createListener, type Listener } from "../node/listener.ts";
import { PostgresKeyValues } from "./key_values.ts";
import { PostgresObjects } from "./objects.ts";
import { createTables, type Query } from "./query.ts";
import { PostgresRateLimits } from "./rate_limits.ts";

const CLEANUP_MS = 45_000;

interface Options {
  cleanupSecret?: string | undefined;
  limits?: Record<Limit, number>;
  files?: PublicFiles;
}

export function createPostgresListener(settings: Settings, query: Query, { cleanupSecret, limits, files }: Options = {}): Listener["listen"] {
  const keyValues = new PostgresKeyValues(query);
  const rateLimits = new PostgresRateLimits(query, settings.GITHUB_CLIENT_SECRET, limits);
  const accounts = new PostgresObjects<Account>(query, { name: "account", type: Account, create: (storage) => new Account(storage, envOf()) });
  const boards = new PostgresObjects<Board>(query, { name: "board", type: Board, create: (storage) => new Board(storage, envOf()) });
  const envOf = (): Env => ({
    ...settings,
    OAUTH_KV: keyValues as unknown as KVNamespace,
    OAUTH_PROVIDER: undefined!,
    accountOf: (person) => accounts.get(person),
    boardOf: (repository) => boards.get(repository),
    isWithinLimit: (limit, caller) => rateLimits.isWithin(limit, caller),
  });
  const { listen, purgeExpired } = createListener(settings, envOf, { isBehindProxy: true, ...(files ? { files } : {}) });
  let ready: Promise<void> | undefined;

  return async (incoming, outgoing) => {
    try {
      ready ??= createTables(query);
      await ready;
    } catch (error) {
      ready = undefined;
      console.error("database_unavailable", error);
      outgoing.writeHead(503, { "Retry-After": "10" }).end("The database isn't answering");
      return;
    }
    if (incoming.url !== "/cleanup") return listen(incoming, outgoing);
    if (!cleanupSecret || !isSame(incoming.headers.authorization ?? "", `Bearer ${cleanupSecret}`)) {
      outgoing.writeHead(401).end();
      return;
    }
    const until = Date.now() + CLEANUP_MS;
    try {
      await boards.runAlarms(until);
      await accounts.runAlarms(until);
      await keyValues.forgetExpired();
      await rateLimits.forgetOld();
      await purgeExpired();
      outgoing.writeHead(204).end();
    } catch (error) {
      console.error("cleanup_failed", error);
      outgoing.writeHead(500).end();
    }
  };
}

function isSame(given: string, expected: string): boolean {
  const [one, other] = [Buffer.from(given), Buffer.from(expected)];
  return one.length === other.length && timingSafeEqual(one, other);
}
