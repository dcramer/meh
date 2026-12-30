import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Account } from "../src/account.ts";
import type { Env } from "../src/env.ts";
import { MemoryDatabase } from "../src/hosts/postgres/memory_database.ts";
import { CLIENT_ID, CLIENT_SECRET, FakeGitHub, PRIVATE_KEY } from "./fake_github.ts";

const MINUTE = 60_000;

beforeEach(() => void vi.useFakeTimers({ now: Date.now(), toFake: ["Date"] }));
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("doesn't use up its lookups while a page is open for an hour", async () => {
  const github = new FakeGitHub();
  vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
    const { body, status } = await github.answer({ url, method: init.method ?? "GET", headers: new Headers(init.headers), text: async () => String(init.body) });
    return new Response(body, { status });
  });
  const database = new MemoryDatabase();
  const storage = { id: 1, sql: database, transaction: <T>(act: () => T) => database.transaction(act), alarm: async () => 1, setAlarm: async () => {}, clear: async () => {} };
  const account = new Account(storage, { GITHUB_CLIENT_ID: CLIENT_ID, GITHUB_CLIENT_SECRET: CLIENT_SECRET, GITHUB_PRIVATE_KEY: PRIVATE_KEY } as Env);
  await account.signIn({ id: 1, login: "ada" }, { repositories: [], isComplete: true }, Date.now());
  await account.findRepository("acme/rocket");
  await account.useRepository(42, "acme/rocket");
  for (let i = 0; i < 240; i++) {
    vi.setSystemTime(Date.now() + MINUTE / 4);
    expect(await account.findRepository("acme/rocket")).toEqual({ id: 42, name: "acme/rocket" });
  }
  expect(github.requests.filter((request) => request.endsWith("/installation")).length).toBeLessThan(10);
});
