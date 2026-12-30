import type { PGlite } from "@electric-sql/pglite";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { afterAll, afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import type { Storage } from "../src/host.ts";
import { PostgresKeyValues } from "../src/hosts/postgres/key_values.ts";
import { createPostgresListener } from "../src/hosts/postgres/listener.ts";
import { PostgresObjects } from "../src/hosts/postgres/objects.ts";
import { createTables, type Query } from "../src/hosts/postgres/query.ts";
import { PostgresRateLimits } from "../src/hosts/postgres/rate_limits.ts";
import { openEmptyPostgres } from "./empty_postgres.ts";
import { PRIVATE_KEY } from "./fake_github.ts";

let database: PGlite;
let asked: string[] = [];
const query: Query = async (text, values) => {
  asked.push(text);
  return (await database.query(text, values)).rows as any[];
};
beforeAll(async () => {
  database = await openEmptyPostgres();
  await Promise.all([createTables(query), createTables(query)]);
});
beforeEach(async () => {
  for (const table of ["objects", "key_values", "calls"]) await database.query(`DELETE FROM gboards_${table}`);
  asked = [];
});
afterEach(() => void vi.useRealTimers());
afterAll(() => database.close());

class Counter {
  constructor(private readonly storage: Storage) {}

  reload() {
    this.storage.sql.exec("CREATE TABLE IF NOT EXISTS counts (amount INTEGER NOT NULL)");
  }

  async add(amount: number, between?: string): Promise<number> {
    this.storage.sql.exec("INSERT INTO counts (amount) VALUES (?)", amount);
    if (between) await gates.get(between)?.();
    if (amount > 100) await this.storage.setAlarm(Date.now() - 1);
    if (amount < 0) throw new Error("negative");
    return this.total();
  }

  async total(): Promise<number> {
    return this.storage.sql.exec<{ total: number }>("SELECT coalesce(sum(amount), 0) AS total FROM counts").one().total;
  }

  async alarm() {
    await this.storage.clear();
  }
}

const gates = new Map<string, () => Promise<unknown>>();
const server = () => new PostgresObjects<Counter>(query, { name: "counter", type: Counter, create: (storage) => new Counter(storage) });

it("shows one server what another one wrote", async () => {
  const [one, other] = [server(), server()];
  expect([await one.get(7).add(1), await other.get(7).add(2), await one.get(7).add(3), await other.get(7).total(), await other.get(8).total()]).toEqual([1, 3, 6, 6, 0]);
});

it("counts every call once when servers write at the same time", async () => {
  const servers = [server(), server(), server()];
  await Promise.all(Array.from({ length: 30 }, (_, at) => servers[at % 3]!.get(7).add(1)));
  expect(await server().get(7).total()).toBe(30);
});

it("does a call again when another server wrote in the middle of it", async () => {
  const [one, other] = [server(), server()];
  let times = 0;
  gates.set("race", async () => ++times === 1 && other.get(7).add(10));
  expect(await one.get(7).add(1, "race")).toBe(11);
  expect(times).toBe(2);
  expect(await other.get(7).total()).toBe(11);
});

it("keeps what a failed call wrote, as every host does", async () => {
  const one = server();
  await expect(one.get(7).add(-1)).rejects.toThrow("negative");
  expect(await server().get(7).total()).toBe(-1);
});

it("never brings back what it couldn't write", async () => {
  let isAway = false;
  const flaky: Query = (text, values) => (isAway && text.startsWith("UPDATE") ? Promise.reject(new Error("away")) : query(text, values));
  const counter = new PostgresObjects<Counter>(flaky, { name: "counter", type: Counter, create: (storage) => new Counter(storage) }).get(7);
  await counter.add(1);
  isAway = true;
  await expect(counter.add(10)).rejects.toThrow("away");
  isAway = false;
  expect([await counter.total(), await server().get(7).total(), await counter.add(2)]).toEqual([1, 1, 3]);
});

it("cleans up the others when one can't be read, and tries that one later", async () => {
  await server().get(7).add(101);
  await server().get(8).add(101);
  await database.query("UPDATE gboards_objects SET data = $1, alarm_at = 1 WHERE id = 7", [new Uint8Array([1, 2, 3])]);
  await server().runAlarms(Date.now() + 5_000);
  const left = (await database.query<{ id: number; alarm_at: number }>("SELECT id, alarm_at FROM gboards_objects")).rows;
  expect(left.map(({ id }) => id)).toEqual([7]);
  expect(Number(left[0]!.alarm_at)).toBeGreaterThan(Date.now());
});

it("writes nothing for a call that only reads, and remembers only so many", async () => {
  const one = server();
  expect(await one.get(7).total()).toBe(0);
  expect(asked.filter((text) => !text.startsWith("SELECT"))).toEqual([]);
  const [first, second] = [(one as any).kept.get(7), one.get(1_000)];
  for (let id = 1_000; id < 1_199; id++) await one.get(id).total();
  expect(await one.get(7).total()).toBe(0);
  expect((one as any).kept.get(7)).toBe(first);
  for (let id = 2_000; id < 2_100; id++) await one.get(id).total();
  expect([(one as any).kept.size, (one as any).kept.has(7), (one as any).kept.has(1_000), await second.total()]).toEqual([200, true, false, 0]);
  await expect(one.get(-1).total()).rejects.toThrow("whole number");
});

it("runs an alarm that's due before the next call, or at the cleanup", async () => {
  const [one, other] = [server(), server()];
  await one.get(7).add(101);
  await one.get(8).add(101);
  expect(await other.get(7).add(1)).toBe(1);
  await other.runAlarms(Date.now() + 5_000);
  expect((await database.query("SELECT id FROM gboards_objects")).rows).toEqual([{ id: 7 }]);
  expect(await one.get(8).total()).toBe(0);
  expect(await one.get(7).total()).toBe(1);
});

it("keeps values until they expire, and lists them in pages", async () => {
  vi.useFakeTimers({ toFake: ["Date"], now: 1_000_000 });
  const values = new PostgresKeyValues(query);
  await values.put("grant:1:a", '{"a":1}', { expirationTtl: 60, metadata: { of: 1 } });
  await values.put("grant:1:b", "b");
  await values.put("grant_1:c", "c");
  await values.put("grant:2:d", "d");
  expect(await values.get("grant:1:a", { type: "json" })).toEqual({ a: 1 });
  expect(await values.list({ prefix: "grant:1:" })).toMatchObject({ keys: [{ name: "grant:1:a", metadata: { of: 1 }, expiration: 1_060 }, { name: "grant:1:b" }], list_complete: true });
  const first = await values.list({ prefix: "grant:", limit: 2 });
  expect(first).toMatchObject({ list_complete: false, cursor: "grant:1:b" });
  expect((await values.list({ prefix: "grant:", limit: 2, cursor: first.cursor! })).keys).toEqual([{ name: "grant:2:d" }]);
  vi.setSystemTime(1_060_000);
  expect(await values.get("grant:1:a")).toBeNull();
  await values.forgetExpired();
  expect((await database.query("SELECT key FROM gboards_key_values ORDER BY key")).rows).toHaveLength(3);
});

it("limits each caller for a minute, on all servers together, and keeps no address", async () => {
  vi.useFakeTimers({ toFake: ["Date"], now: 1_000_000 });
  const most = { strangers: 1, viewers: 1, callers: 1, registrations: 1 };
  const [one, other] = [new PostgresRateLimits(query, "secret", most), new PostgresRateLimits(query, "secret", most)];
  expect([await one.isWithin("strangers", "1.2.3.4"), await other.isWithin("strangers", "1.2.3.4"), await other.isWithin("viewers", "1.2.3.4")]).toEqual([true, false, true]);
  expect(JSON.stringify((await database.query("SELECT * FROM gboards_calls")).rows)).not.toContain("1.2.3.4");
  vi.setSystemTime(1_060_000);
  expect(await one.isWithin("strangers", "1.2.3.4")).toBe(true);
});

it("cleans up only for who knows the secret, and says so when the database is away", async () => {
  const settings = { PUBLIC_URL: "http://localhost", GITHUB_CLIENT_ID: "a", GITHUB_CLIENT_SECRET: "b", GITHUB_PRIVATE_KEY: PRIVATE_KEY, GITHUB_APP_SLUG: "c" };
  let isAway = true;
  const flaky: Query = (text, values) => (isAway ? Promise.reject(new Error("away")) : query(text, values));
  const listen = createPostgresListener(settings, flaky, { cleanupSecret: "long secret" });
  const open = createPostgresListener(settings, query);
  const http = createServer((incoming, outgoing) => void (incoming.headers["x-open"] ? open : listen)(incoming, outgoing)).listen(0, "127.0.0.1");
  await new Promise((resolve) => http.once("listening", resolve));
  const status = async (headers: Record<string, string>) => (await fetch(`http://127.0.0.1:${(http.address() as AddressInfo).port}/cleanup`, { headers })).status;
  try {
    expect(await status({ Authorization: "Bearer long secret" })).toBe(503);
    isAway = false;
    expect(await status({ Authorization: "Bearer long secret" })).toBe(204);
    expect([await status({}), await status({ Authorization: "Bearer wrong" }), await status({ "X-Open": "1", Authorization: "Bearer undefined" })]).toEqual([401, 401, 401]);
  } finally {
    http.close();
  }
});
