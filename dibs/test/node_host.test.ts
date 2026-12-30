import { spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdtempSync, readdirSync, rmSync, statSync } from "node:fs";
import { request } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Account } from "../src/account.ts";
import { Database } from "../src/hosts/node/database.ts";
import { asRequest, visitorOf } from "../src/hosts/http.ts";
import { KeyValues } from "../src/hosts/node/key_values.ts";
import { Objects } from "../src/hosts/node/objects.ts";
import { RateLimits } from "../src/hosts/node/rate_limits.ts";
import { readSettings } from "../src/hosts/settings.ts";
import type { Storage } from "../src/host.ts";
import { PRIVATE_KEY } from "./fake_github.ts";
import { freePort } from "./harness.ts";

const SETTINGS = { PUBLIC_URL: "https://board.example", GITHUB_CLIENT_ID: "a", GITHUB_CLIENT_SECRET: "b", GITHUB_PRIVATE_KEY: PRIVATE_KEY, GITHUB_APP_SLUG: "c" };

let folder: string;
beforeEach(() => void (folder = mkdtempSync(join(tmpdir(), "dibs-"))));
afterEach(() => {
  vi.useRealTimers();
  rmSync(folder, { recursive: true, force: true });
});

class Counter {
  constructor(private readonly storage: Storage) {}
  reload() {}

  async add(by: { amount: number }): Promise<{ total: number }> {
    this.storage.sql.exec("CREATE TABLE IF NOT EXISTS counts (amount INTEGER NOT NULL)");
    this.storage.sql.exec("INSERT INTO counts (amount) VALUES (?)", by.amount);
    if (by.amount > 100) await this.storage.setAlarm(Date.now() - 1);
    return this.storage.sql.exec<{ total: number }>("SELECT sum(amount) AS total FROM counts").one();
  }

  async peek(): Promise<number> {
    return this.storage.sql.exec("SELECT 1 FROM sqlite_master").toArray().length;
  }

  async alarm() {
    await this.storage.clear();
  }
}

const counters = () => {
  const alarms = new Database(join(folder, "shared.sqlite"));
  const objects = new Objects<Counter>(folder, alarms, { name: "counters", type: Counter, create: (storage) => new Counter(storage) });
  return { objects, stop: () => (objects.close(), alarms.close()) };
};

it("keeps what an object wrote when it's closed and opened again", async () => {
  const first = counters();
  await first.objects.get(7).add({ amount: 2 });
  first.objects.closeIdle(Date.now() + 1);
  expect(await first.objects.get(7).add({ amount: 3 })).toEqual({ total: 5 });
  first.stop();
  const second = counters();
  expect(await second.objects.get(7).add({ amount: 1 })).toEqual({ total: 6 });
  expect(await second.objects.get(8).add({ amount: 1 })).toEqual({ total: 1 });
  second.stop();
});

it("keeps no file and no memory for an object that wrote nothing", async () => {
  const { objects, stop } = counters();
  expect(await objects.get(9).peek()).toBe(0);
  expect((objects as any).open.size).toBe(0);
  expect(readdirSync(join(folder, "counters"))).toEqual([]);
  await expect(objects.get(-1).peek()).rejects.toThrow("whole number");
  stop();
});

it("runs an alarm once, also after a restart, and then deletes everything", async () => {
  const first = counters();
  await first.objects.get(7).add({ amount: 101 });
  first.stop();
  const second = counters();
  await second.objects.runAlarms();
  expect(readdirSync(join(folder, "counters"))).toEqual([]);
  expect(await second.objects.get(7).add({ amount: 1 })).toEqual({ total: 1 });
  await second.objects.runAlarms();
  expect(await second.objects.get(7).add({ amount: 1 })).toEqual({ total: 2 });
  second.stop();
});

it("runs an alarm again that a crash interrupted, and keeps one that was set meanwhile", async () => {
  const alarms = new Database(join(folder, "shared.sqlite"));
  let reached!: () => void;
  const isRunning = new Promise<void>((resolve) => (reached = resolve));
  const seen: (number | null)[] = [];
  class Sleeper {
    constructor(private readonly storage: Storage) {}
    reload() {}
    async wakeAt(at: number) {
      await this.storage.setAlarm(at);
      return this.storage.alarm();
    }
    async alarm() {
      seen.push(await this.storage.alarm());
      reached();
      if (seen.length === 1) await new Promise(() => {});
    }
  }
  const sleepers = () => new Objects<Sleeper>(folder, alarms, { name: "sleepers", type: Sleeper, create: (storage) => new Sleeper(storage) });
  const [first, second] = [sleepers(), sleepers()];
  const due = Date.now() - 1;
  expect(await first.get(7).wakeAt(due)).toBe(due);
  void first.runAlarms();
  await isRunning;
  await second.runAlarms();
  await second.runAlarms();
  expect(seen).toEqual([null, null]);
  await second.get(7).wakeAt(due);
  const again = second.runAlarms();
  const later = Date.now() + 60_000;
  await second.get(7).wakeAt(later);
  await again;
  expect(alarms.exec("SELECT at FROM alarms").one()).toEqual({ at: later });
  alarms.close();
});

it("never lets a sign-in outlive a sign-out, and serves an account that's just being deleted", async () => {
  const alarms = new Database(join(folder, "shared.sqlite"));
  const accounts = new Objects<Account>(folder, alarms, { name: "accounts", type: Account, create: (storage) => new Account(storage, {} as any) });
  const account = accounts.get(7);
  const user = { id: 7, login: "ada" } as any;
  const listing = { repositories: [], isComplete: true };
  const signIn = (startedAt: number) => account.signIn(user, listing, startedAt);
  await signIn(Date.now());
  const [person] = await Promise.all([signIn(Date.now() + 1), account.signOut()]);
  expect(await account.isSignedIn(person!.generation)).toBe(false);
  vi.useFakeTimers({ toFake: ["Date"], now: Date.now() + 41 * 24 * 60 * 60_000 });
  const [, isSignedIn, again] = await Promise.all([account.alarm(), account.isSignedIn(person!.generation), signIn(Date.now())]);
  expect([isSignedIn, await account.isSignedIn(again!.generation)]).toEqual([false, true]);
  accounts.close();
  alarms.close();
});

it("only calls what an object has", () => {
  const { objects, stop } = counters();
  const counter = objects.get(7) as any;
  expect([counter.then, counter.toString, counter.storage]).toEqual([undefined, undefined, undefined]);
  stop();
});

it("undoes a transaction that fails", () => {
  const database = new Database(join(folder, "one.sqlite"));
  database.exec("CREATE TABLE a (b INTEGER)");
  expect(() =>
    database.transaction(() => {
      database.exec("INSERT INTO a VALUES (?)", 1);
      throw new Error("no");
    }),
  ).toThrow("no");
  expect(database.exec("SELECT * FROM a").toArray()).toEqual([]);
  expect(() => database.exec("SELECT * FROM a").one()).toThrow();
  database.close();
});

it("keeps values until they expire, and lists them in pages", async () => {
  vi.useFakeTimers({ toFake: ["Date"], now: 1_000_000 });
  const database = new Database(join(folder, "one.sqlite"));
  const values = new KeyValues(database);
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
  expect((await values.list({ prefix: "grant:1:" })).keys).toEqual([{ name: "grant:1:b" }]);
  values.forgetExpired();
  expect(database.exec("SELECT count(*) AS left FROM key_values").one()).toEqual({ left: 3 });
  database.close();
});

it("limits each caller on their own, for a minute", () => {
  vi.useFakeTimers({ toFake: ["Date"], now: 1_000_000 });
  const limits = new RateLimits({ strangers: 1, viewers: 1, callers: 1, registrations: 1, networks: 1 });
  expect(["a", "a", "b"].map((caller) => limits.isWithin("strangers", caller))).toEqual([true, false, true]);
  expect(limits.isWithin("viewers", "a")).toBe(true);
  vi.setSystemTime(1_060_000);
  expect(limits.isWithin("strangers", "a")).toBe(true);
});

it("believes only the last proxy about where a request came from, and only if told there is one", () => {
  const incoming = { headers: { "x-forwarded-for": "1.1.1.1, 2.2.2.2" }, socket: { remoteAddress: "3.3.3.3" } } as any;
  expect([visitorOf(incoming, true), visitorOf(incoming, false)]).toEqual(["2.2.2.2", "3.3.3.3"]);
  expect(visitorOf({ ...incoming, headers: {} }, true)).toBe("3.3.3.3");
});

it("never takes another address for its own", async () => {
  const asked = async (url: string, host: string) => {
    const it = await asRequest({ url, method: "GET", rawHeaders: [], headers: { host } } as any, "https:", new AbortController().signal);
    return it instanceof Request ? new URL(it.url).origin : it.status;
  };
  expect(await asked("/a", "board.example")).toBe("https://board.example");
  expect(await asked("//evil.example/a", "board.example")).toBe("https://evil.example");
  expect(await asked("https://evil.example/", "board.example")).toBe("https://evil.example");
  expect(await asked("/", "a b")).toBe(400);
  expect(await asked("https://me:secret@board.example/", "board.example")).toBe(400);
});

it("says what's missing, and refuses an address that isn't encrypted", () => {
  expect(() => readSettings({})).toThrow("PUBLIC_URL, GITHUB_CLIENT_ID");
  expect(() => readSettings({ ...SETTINGS, PUBLIC_URL: "http://board.example" })).toThrow("https://");
  expect(readSettings({ ...SETTINGS, GITHUB_APP_SLUG: '"c"' }).GITHUB_APP_SLUG).toBe("c");
  expect(readSettings(SETTINGS)).toMatchObject({ port: 8787, address: "127.0.0.1", isBehindProxy: false, dataFolder: "data" });
});

it("starts from its one built file, serves its files, and stops when asked", async () => {
  const port = await freePort();
  const data = join(folder, "data");
  const child = spawn(process.execPath, ["dist/node.js"], {
    env: { ...SETTINGS, PUBLIC_URL: `http://localhost:${port}`, PORT: String(port), DATA_FOLDER: data },
    stdio: ["ignore", "pipe", "inherit"],
  });
  const ended = once(child, "exit");
  await once(child.stdout, "data");
  const url = `http://localhost:${port}`;
  const [page, style, other] = await Promise.all([fetch(url), fetch(`${url}/board.css`), fetch(`${url}/_headers`)]);
  expect(await page.text()).toContain("Sign in with GitHub");
  expect([style.headers.get("Content-Type"), style.headers.get("X-Content-Type-Options")]).toEqual(["text/css; charset=utf-8", "nosniff"]);
  expect(other.status).toBe(404);
  expect((await fetch(`${url}/token`, { method: "POST", body: "a".repeat(1_100_000) }).catch(() => ({ status: 413 }))).status).toBe(413);
  for (let i = 1; i <= 20; i++) expect((await fetch(`${url}/a/b/board.json`, { headers: { Cookie: `__Host-dibs=${i}.${"a".repeat(72)}` } })).status).toBe(401);
  expect(readdirSync(join(data, "accounts"))).toEqual([]);
  const wrong = await new Promise((resolve) => request({ port, headers: { Host: "evil.example" } }, (response) => resolve(response.resume().statusCode)).end());
  expect(wrong).toBe(421);
  expect([statSync(data).mode & 0o777, statSync(join(data, "dibs.sqlite")).mode & 0o777]).toEqual([0o700, 0o600]);
  child.kill("SIGINT");
  child.kill("SIGTERM");
  expect(await ended).toEqual([0, null]);
  expect(existsSync(join(data, "dibs.sqlite-wal"))).toBe(false);
});
