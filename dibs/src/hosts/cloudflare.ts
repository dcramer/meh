import { DurableObject, env as bindings } from "cloudflare:workers";
import { Account as AccountCore } from "../account.ts";
import { Board as BoardCore } from "../board.ts";
import type { Env, Settings } from "../env.ts";
import type { Limit, Remote, Storage } from "../host.ts";
import { createServer } from "../server.ts";

interface Bindings extends Settings {
  OAUTH_KV: KVNamespace;
  ACCOUNT: DurableObjectNamespace<Account>;
  BOARD: DurableObjectNamespace<Board>;
  STRANGERS: RateLimit;
  VIEWERS: RateLimit;
  CALLERS: RateLimit;
  REGISTRATIONS: RateLimit;
  NETWORKS: RateLimit;
}

const RATE_LIMITS = { strangers: "STRANGERS", viewers: "VIEWERS", callers: "CALLERS", registrations: "REGISTRATIONS", networks: "NETWORKS" } as const satisfies Record<Limit, keyof Bindings>;

const storageOf = (state: DurableObjectState): Storage => ({
  id: Number(state.id.name),
  sql: state.storage.sql,
  transaction: (act) => state.storage.transactionSync(act),
  alarm: () => state.storage.getAlarm(),
  setAlarm: (at) => state.storage.setAlarm(at),
  clear: () => state.storage.deleteAll(),
});

abstract class Hosted<Core extends object> extends DurableObject<Bindings> {
  protected abstract readonly core: Core & { alarm(): Promise<void> };

  call(name: string, values: unknown[]): unknown {
    return (this.core as Record<string, any>)[name](...values);
  }

  override alarm(): Promise<void> {
    return this.core.alarm();
  }
}

export class Account extends Hosted<AccountCore> {
  protected readonly core = new AccountCore(storageOf(this.ctx), envOf(this.env));
}

export class Board extends Hosted<BoardCore> {
  protected readonly core = new BoardCore(storageOf(this.ctx), envOf(this.env));
}

function remote<Core extends object>(type: { prototype: Core }, stub: { call(name: string, values: unknown[]): Promise<unknown> }): Remote<Core> {
  return new Proxy({} as Remote<Core>, {
    get: (_, name) => (typeof name === "string" && Object.hasOwn(type.prototype, name) ? (...values: unknown[]) => stub.call(name, values) : undefined),
  });
}

function envOf(own: Bindings): Env {
  return {
    ...own,
    OAUTH_PROVIDER: undefined!,
    accountOf: (person) => remote(AccountCore, own.ACCOUNT.getByName(String(person)) as any),
    boardOf: (repository) => remote(BoardCore, own.BOARD.getByName(String(repository)) as any),
    isWithinLimit: async (limit, caller) => (await own[RATE_LIMITS[limit]].limit({ key: caller })).success,
  };
}

const server = createServer((bindings as unknown as Bindings).PUBLIC_URL, { readsClientDocuments: true });

export default {
  fetch: (request, own, ctx) => server.fetch(request, envOf(own), ctx, request.headers.get("CF-Connecting-IP") ?? "unknown"),
  scheduled: (_event, own) => server.purgeExpired(envOf(own)),
} satisfies ExportedHandler<Bindings>;
