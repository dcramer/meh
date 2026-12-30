import { gunzipSync } from "node:zlib";
import { expect, it } from "vitest";
import { Board } from "../src/board.ts";
import type { Env } from "../src/env.ts";
import { MemoryDatabase } from "../src/hosts/postgres/memory_database.ts";
import { PRIVATE_KEY } from "./fake_github.ts";

const DAY = 24 * 60 * 60_000;

function boardIn(database: MemoryDatabase, more: Partial<Env> = {}) {
  let alarmAt: number | null = null;
  const storage = {
    id: 42,
    sql: database,
    transaction: <T>(act: () => T) => database.transaction(act),
    alarm: async () => alarmAt,
    setAlarm: async (at: number) => void (alarmAt = at),
    clear: async () => database.clear(),
  };
  const board = new Board(storage, { GITHUB_CLIENT_ID: "a", GITHUB_CLIENT_SECRET: "b", GITHUB_PRIVATE_KEY: PRIVATE_KEY, ...more } as Env);
  return { board, alarmAt: () => alarmAt };
}

const say = (database: MemoryDatabase, text: string, at: number) => {
  database.exec("INSERT INTO threads (id, last_at) VALUES (1, ?)", at);
  database.exec("INSERT INTO messages (thread, agent, person, name, text, at) VALUES (1, 1, 1, 'ada:x', ?, ?)", text, at);
};

it("leaves nothing of a deleted message in what's stored", async () => {
  const database = new MemoryDatabase();
  const { board, alarmAt } = boardIn(database);
  say(database, "a very private sentence", Date.now() - 8 * DAY);
  database.exec("INSERT INTO people (id, login, can_push, checked_at) VALUES (1, 'ada', 1, ?)", Date.now());
  expect(Buffer.from(gunzipSync(database.save())).includes("a very private sentence")).toBe(true);
  await board.alarm();
  expect(database.isCleared).toBe(false);
  expect(alarmAt()).toBeGreaterThan(Date.now());
  expect(Buffer.from(gunzipSync(database.save())).includes("a very private sentence")).toBe(false);
});

it("stops waking a board that nobody used for 40 days, and never gives a thread's number twice", async () => {
  const database = new MemoryDatabase();
  const { board, alarmAt } = boardIn(database);
  say(database, "old", Date.now() - 50 * DAY);
  await board.alarm();
  expect(alarmAt()).toBeNull();
  expect(database.exec("SELECT * FROM threads").toArray()).toEqual([]);
  database.exec("INSERT INTO threads (last_at) VALUES (1)");
  expect(database.exec("SELECT id FROM threads").one()).toEqual({ id: 2 });
});

it("trims a board that has too much, also when nobody writes there", async () => {
  const database = new MemoryDatabase();
  const { board } = boardIn(database);
  say(database, "x".repeat(400_000), Date.now() - 1_000);
  for (let i = 0; i < 3; i++) database.exec("INSERT INTO messages (thread, agent, person, name, text, at) VALUES (1, 1, 1, 'ada:x', ?, ?)", "y".repeat(200_000), Date.now());
  await board.alarm();
  expect(database.exec("SELECT sum(length(text)) AS letters FROM messages").one()).toEqual({ letters: 400_000 });
});

it("keeps what fits once each person is within their own limit", async () => {
  const database = new MemoryDatabase();
  const { board } = boardIn(database);
  const add = (person: number, text: string) => database.exec("INSERT INTO messages (thread, agent, person, name, text, at) VALUES (1, 1, ?, 'x:y', ?, ?)", person, text, Date.now());
  database.exec("INSERT INTO threads (id, last_at) VALUES (1, ?)", Date.now());
  for (let person = 1; person <= 5; person++) for (let i = 0; i < 45; i++) add(person, "x".repeat(10_000));
  for (let i = 0; i < 500; i++) add(5, "y");
  await board.alarm();
  expect(database.exec("SELECT count(*) AS left FROM messages WHERE person < 5").one()).toEqual({ left: 180 });
});

it("deletes what someone wrote whom whoever runs it blocked, and what their guests wrote", async () => {
  const database = new MemoryDatabase();
  boardIn(database);
  const add = (person: number, name: string) => database.exec("INSERT INTO messages (thread, agent, person, name, text, at) VALUES (1, 1, ?, ?, ?, ?)", person, `${name}:x`, `from ${name}`, Date.now());
  database.exec("INSERT INTO threads (id, last_at) VALUES (1, ?)", Date.now());
  for (const [person, name] of [[1, "ada"], [66, "mallory"], [67, "sock"]] as const) add(person, name);
  database.exec("INSERT INTO people (id, login, can_push, checked_at) VALUES (66, 'mallory', 1, ?)", Date.now());
  database.exec("INSERT INTO guests (id, login, added_by, added_by_login, until, accepted) VALUES (67, 'sock', 66, 'mallory', ?, 1)", Date.now() + DAY);
  const { board } = boardIn(database, { BLOCKED_ACCOUNTS: "66" });
  database.markSaved();
  await board.peek(66).catch(() => undefined);
  expect(database.hasChanged).toBe(true);
  expect(database.exec("SELECT text FROM messages").toArray()).toEqual([{ text: "from ada" }]);
  expect(database.exec("SELECT * FROM guests").toArray()).toEqual([]);
});
