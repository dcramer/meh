import { afterEach, describe, expect, it, vi } from "vitest";
import { MemoryMessageBus } from "../src/buses/memory.ts";
import { HEARTBEAT_MS, LONGEST_OUTAGE_MS, PostgresMessageBus } from "../src/buses/postgres.ts";
import { TopicCipher } from "../src/buses/topic_cipher.ts";
import { randomId } from "../src/crypto.ts";
import { Deliveries } from "../src/deliveries.ts";
import type { MessageBus } from "../src/message_bus.ts";
import { Suspensions } from "../src/suspensions.ts";
import { TestPostgres } from "./postgres.ts";

const SECRET = "encryption-secret-0123456789abcdef0123456789";
const undo: (() => unknown)[] = [];
afterEach(async () => {
  for (const its of undo.splice(0).reverse()) await its();
  vi.restoreAllMocks();
});

async function startPostgres(): Promise<TestPostgres> {
  const server = await TestPostgres.start();
  undo.push(() => server.close());
  return server;
}

async function connect(server: TestPostgres, secret = SECRET): Promise<PostgresMessageBus> {
  const bus = await PostgresMessageBus.connect(server.database, server.listen, secret);
  undo.push(() => bus.close());
  return bus;
}

const silenceLog = () => vi.spyOn(console, "error").mockImplementation(() => {});
function useFakeTimers(): void {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "setTimeout", "clearTimeout", "Date"] });
  undo.push(() => vi.useRealTimers());
}
const settled = async (isDone: () => boolean | Promise<boolean>): Promise<void> => {
  const from = performance.now();
  while (!(await isDone())) {
    if (performance.now() - from > 3000) throw new Error("It never happened");
    await new Promise((done) => setImmediate(done));
  }
};
const countOf = async (server: TestPostgres, table: string): Promise<number> => (await server.database.query(`SELECT 1 FROM ${table}`)).length;

const PAIRS: [string, () => Promise<[MessageBus, MessageBus]>][] = [
  ["in memory", async () => {
    const bus = new MemoryMessageBus();
    return [bus, bus];
  }],
  ["over Postgres", async () => {
    const server = await startPostgres();
    return [await connect(server), await connect(server)];
  }],
];

describe.each(PAIRS)("a message bus %s", (_, start) => {
  it("passes messages between instances until nobody listens", async () => {
    const [here, there] = await start();
    const topic = randomId();
    const got: string[] = [];
    expect(await here.hasSubscribers(topic)).toBe(false);
    expect(await here.publish(topic, "nobody")).toBe(0);
    const subscription = await there.subscribe([topic, `${topic}:other`], (message) => got.push(message));
    expect(await here.hasSubscribers(topic)).toBe(true);
    expect(await here.publish(topic, "é")).toBe(1);
    await here.publish(`${topic}:other`, "x".repeat(1_500_000));
    await vi.waitFor(() => expect(got.map((message) => message.length)).toEqual([1, 1_500_000]));
    expect(got[0]).toBe("é");
    await subscription.unsubscribe();
    expect(await here.hasSubscribers(topic)).toBe(false);
  });

  it("keeps one listener when another of the same topic leaves", async () => {
    const [here] = await start();
    const topic = randomId();
    const got: string[] = [];
    const first = await here.subscribe([topic], () => got.push("first"));
    await here.subscribe([topic], () => got.push("second"));
    await first.unsubscribe();
    await here.publish(topic, "x");
    await vi.waitFor(() => expect(got).toEqual(["second"]));
  });

  it("counts, leases and keeps values for all instances", async () => {
    const [here, there] = await start();
    const name = randomId();
    expect([await here.increment(name, 60), await there.increment(name, 60)]).toEqual([1, 2]);
    const lease = (bus: MessageBus, id: string, seconds = 60) => bus.acquireLease(`${name}:leases`, id, seconds);
    expect([await lease(here, "one"), (await lease(there, "two")).toSorted()]).toEqual([["one"], ["one", "two"]]);
    await there.releaseLease(`${name}:leases`, "two");
    expect((await lease(here, "three")).toSorted()).toEqual(["one", "three"]);
    await here.saveSuspension(`${name}:a`, "é");
    expect(await there.findSuspensions([`${name}:a`, `${name}:b`])).toEqual(["é", undefined]);
    await there.deleteSuspensions([`${name}:a`, `${name}:b`]);
    expect(await here.findSuspensions([`${name}:a`])).toEqual([undefined]);
    await here.ping();
  });

  it("forgets a lease that wasn't renewed", async () => {
    const [here] = await start();
    const name = randomId();
    await here.acquireLease(name, "ended", 0);
    await here.acquireLease(name, "renewed", 1);
    await here.renewLease(name, "renewed", 60, 9);
    expect(await here.acquireLease(name, "last", 60)).toEqual(expect.arrayContaining(["renewed", "last"]));
    expect(await here.acquireLease(name, "last", 60)).not.toContain("ended");
  });

  it("renews a lease only while it's among the newest", async () => {
    const [here, there] = await start();
    const name = randomId();
    for (const id of ["1", "2", "3"]) await here.acquireLease(name, id, 60);
    expect([await there.renewLease(name, "1", 60, 2), await there.renewLease(name, "2", 60, 2), await there.renewLease(name, "1", 60, 3)]).toEqual([false, true, true]);
  });

  it("is left by all listeners of a topic, also at the same time", async () => {
    const [here] = await start();
    const [one, two, both] = [randomId(), randomId(), randomId()];
    const all = [await here.subscribe([one, both], () => {}), await here.subscribe([two, both], () => {})];
    await Promise.all(all.map((its) => its.unsubscribe()));
    expect(await Promise.all([one, two, both].map((topic) => here.hasSubscribers(topic)))).toEqual([false, false, false]);
  });
});

it("shows Postgres neither topics, messages nor values", async () => {
  const server = await startPostgres();
  const bus = await connect(server);
  await bus.subscribe(["secret-topic"], () => {});
  await bus.publish("secret-topic", "secret-message");
  await bus.saveSuspension("secret-name", "secret-value");
  await bus.increment("secret-counter", 60);
  await bus.acquireLease("secret-holder", "lease", 60);
  expect(server.statements.length).toBeGreaterThan(3);
  const seen = server.statements.flatMap(({ text, values }) => [text, ...values.map((value) => (value instanceof Uint8Array ? Buffer.from(value).toString("latin1") : JSON.stringify(value)))]).join("\n");
  for (const text of ["secret", Buffer.from("secret").toString("base64").slice(0, 7)]) expect(seen).not.toContain(text);
});

it("keeps no message once it was read, and none that nobody listens to", async () => {
  const server = await startPostgres();
  const [here, there] = [await connect(server), await connect(server)];
  const got: string[] = [];
  for (const bus of [here, there]) await bus.subscribe(["topic"], (message) => got.push(message));
  expect(await here.publish("topic", "x")).toBe(2);
  expect(await here.publish("nobody", "x")).toBe(0);
  await vi.waitFor(() => expect(got).toEqual(["x", "x"]));
  expect(await countOf(server, "messages")).toBe(0);
});

it("passes on many large messages at once", async () => {
  const server = await startPostgres();
  const [here, there] = [await connect(server), await connect(server)];
  const sizes: number[] = [];
  await there.subscribe(["topic"], (message) => sizes.push(message.length));
  await Promise.all(Array.from({ length: 12 }, () => here.publish("topic", "x".repeat(300_000))));
  await vi.waitFor(() => expect(sizes).toEqual(Array(12).fill(300_000)));
});

it("drops a message that was sealed with another secret, and logs none of it", async () => {
  const log = silenceLog();
  const cipher = new TopicCipher(SECRET);
  expect(() => cipher.open("one", cipher.seal("two", "private"))).toThrow();
  const sealed = cipher.seal("one", "private");
  sealed[sealed.length - 1]! ^= 1;
  expect(() => cipher.open("one", sealed)).toThrow();

  const server = await startPostgres();
  const bus = await connect(server);
  const got: string[] = [];
  await bus.subscribe(["topic"], (message) => got.push(message));
  await server.database.query("INSERT INTO messages (instance, topic, sealed, expires_at) SELECT id, $1, $2, now() + interval '1 minute' FROM instances", [
    cipher.nameOf("topic"),
    Buffer.from("forged-and-long-enough-to-have-a-nonce"),
  ]);
  await bus.publish("topic", "ours");
  await vi.waitFor(() => expect(got).toEqual(["ours"]));
  expect(log.mock.calls.flat().join()).toContain("message_unreadable");
  expect(log.mock.calls.flat().join()).not.toContain("forged");
});

it("gets a message that was sent the moment it began to listen", async () => {
  const server = await startPostgres();
  const [here, there] = [await connect(server), await connect(server)];
  for (let round = 0; round < 10; round++) {
    const topic = randomId();
    const got: string[] = [];
    const subscribing = here.subscribe([topic], (message) => got.push(message));
    await settled(async () => (await there.publish(topic, "early")) > 0);
    await subscribing;
    await vi.waitFor(() => expect(got).toEqual(["early"]));
  }
});

it("reads what was sent while it couldn't hear, without interrupting anyone", async () => {
  silenceLog();
  const server = await startPostgres();
  const [here, there] = [await connect(server), await connect(server)];
  const got: string[] = [];
  const interrupted = vi.fn();
  here.onInterrupted(interrupted);
  await here.subscribe(["topic"], (message) => got.push(message));
  server.isSilent = true;
  expect(await there.publish("topic", "missed")).toBe(1);
  await new Promise((done) => setTimeout(done, 50));
  expect(got).toEqual([]);
  server.isSilent = false;
  server.dropNotifications();
  await vi.waitFor(() => expect(got).toEqual(["missed"]));
  await there.publish("topic", "after");
  await vi.waitFor(() => expect(got).toEqual(["missed", "after"]));
  expect(interrupted).not.toHaveBeenCalled();
});

it("notices a connection that went silent at the next heartbeat", async () => {
  useFakeTimers();
  silenceLog();
  const server = await startPostgres();
  const [here, there] = [await connect(server), await connect(server)];
  const got: string[] = [];
  await here.subscribe(["topic"], (message) => got.push(message));
  server.isSilent = true;
  await there.publish("topic", "missed");
  vi.advanceTimersByTime(HEARTBEAT_MS);
  await settled(() => server.listening === 0);
  server.isSilent = false;
  await vi.advanceTimersByTimeAsync(0);
  await settled(() => got.length > 0);
  expect(got).toEqual(["missed"]);
});

it("listens anew before it's used after a pause", async () => {
  useFakeTimers();
  const log = silenceLog();
  const server = await startPostgres();
  const bus = await connect(server);
  vi.setSystemTime(Date.now() + 10 * 60_000);
  const got: string[] = [];
  await bus.subscribe(["topic"], (message) => got.push(message));
  expect(log.mock.calls.flat().join()).toContain("The instance was paused");
  expect(server.listening).toBe(1);
  await bus.publish("topic", "x");
  await settled(() => got.length > 0);
});

it("fails closed while Postgres is away, says so after a while, and recovers by itself", async () => {
  useFakeTimers();
  silenceLog();
  const server = await startPostgres();
  const bus = await connect(server);
  const [interrupted, stopped] = [vi.fn(), vi.fn()];
  bus.onInterrupted(interrupted);
  bus.onInterrupted(stopped)();
  const left = await bus.subscribe(["left"], () => {});
  server.isAway = true;
  server.dropNotifications();
  await expect(bus.publish("left", "x")).rejects.toThrow();
  await expect(bus.subscribe(["left"], () => {})).rejects.toThrow();
  await expect(bus.ping()).rejects.toThrow();
  await expect(left.unsubscribe()).rejects.toThrow();
  await vi.advanceTimersByTimeAsync(LONGEST_OUTAGE_MS - 1);
  expect(interrupted).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(1);
  expect(interrupted).toHaveBeenCalledOnce();
  expect(stopped).not.toHaveBeenCalled();
  server.isAway = false;
  await vi.advanceTimersByTimeAsync(2000);
  await settled(() => server.listening === 1);
  await bus.ping();
  expect(await bus.hasSubscribers("left")).toBe(true);
  await vi.advanceTimersByTimeAsync(2 * HEARTBEAT_MS - LONGEST_OUTAGE_MS - 2000);
  await settled(async () => !(await bus.hasSubscribers("left")));
});

it("passes a message on once when it can't tell if it was deleted", async () => {
  useFakeTimers();
  silenceLog();
  const server = await startPostgres();
  const bus = await connect(server);
  const got: string[] = [];
  await bus.subscribe(["topic"], (message) => got.push(message));
  await settled(() => server.statements.some(({ text }) => text.startsWith("WITH deleted")));
  server.losesAnswerTo = (values) => values[1] instanceof Array && values[1].length > 0;
  await bus.publish("topic", "x");
  await settled(() => server.losesAnswerTo === undefined);
  await vi.advanceTimersByTimeAsync(2000);
  await bus.publish("topic", "y");
  await settled(() => got.length > 1);
  expect(got).toEqual(["x", "y"]);
  await settled(async () => (await countOf(server, "messages")) === 0);
});

it("doesn't start when no notifications arrive, such as through a pooler", async () => {
  useFakeTimers();
  const server = await startPostgres();
  server.isSilent = true;
  const starting = expect(PostgresMessageBus.connect(server.database, server.listen, SECRET)).rejects.toThrow("has to be a direct connection");
  await settled(() => server.statements.some(({ text }) => text.startsWith("SELECT pg_notify")));
  await new Promise((done) => setImmediate(done));
  await vi.advanceTimersByTimeAsync(5000);
  await starting;
  expect(server.listening).toBe(0);
  expect(await countOf(server, "instances")).toBe(0);
});

it("isn't healthy when only the connection for notifications is lost", async () => {
  silenceLog();
  const server = await startPostgres();
  const bus = await connect(server);
  await bus.ping();
  server.isSilent = true;
  await expect(bus.ping()).rejects.toThrow();
  expect(server.listening).toBe(0);
  server.isSilent = false;
  await bus.ping();
});

it("doesn't count an instance that stopped renewing itself, and tells it when it comes back", async () => {
  useFakeTimers();
  const server = await startPostgres();
  const [here, there] = [await connect(server), await connect(server)];
  const interrupted = vi.fn();
  here.onInterrupted(interrupted);
  await here.subscribe(["topic"], () => {});
  expect(await there.hasSubscribers("topic")).toBe(true);
  await server.database.query("UPDATE instances SET expires_at = now() - interval '1 second'");
  expect(await there.hasSubscribers("topic")).toBe(false);
  expect(await there.publish("topic", "x")).toBe(0);
  vi.advanceTimersByTime(HEARTBEAT_MS);
  await settled(() => interrupted.mock.calls.length > 0);
  expect(await there.hasSubscribers("topic")).toBe(false);
  await here.subscribe(["topic"], () => {});
  expect(await there.hasSubscribers("topic")).toBe(true);
});

it("leaves nothing that would count it as listening once it's closed", async () => {
  const server = await startPostgres();
  const [here, there] = [await connect(server), await connect(server)];
  await here.subscribe(["topic"], () => {});
  await here.close();
  expect(await there.hasSubscribers("topic")).toBe(false);
  expect(await countOf(server, "listeners")).toBe(0);
});

it("deletes what expired, and keeps the rest and suspended accounts", async () => {
  const server = await startPostgres();
  const bus = await connect(server);
  await bus.subscribe(["topic"], () => {});
  await bus.increment("old", 0);
  await bus.increment("new", 60);
  await bus.acquireLease("holder", "old", 0);
  await bus.acquireLease("holder", "new", 60);
  await bus.saveSuspension("account", "{}");
  await server.database.query("INSERT INTO instances VALUES ('gone', now() - interval '1 second')");
  await server.database.query("INSERT INTO listeners VALUES ('topic', 'one', 'gone')");
  await server.database.query("INSERT INTO messages (instance, topic, sealed, expires_at) VALUES ('gone', 'topic', '', now() - interval '1 second')");
  await bus.cleanUp();
  const left = await Promise.all(["messages", "counters", "leases", "instances", "listeners", "suspended_accounts"].map((table) => countOf(server, table)));
  expect(left).toEqual([0, 1, 1, 1, 1, 1]);
});

it("starts counting again once a window ended", async () => {
  const bus = await connect(await startPostgres());
  expect([await bus.increment("name", 0), await bus.increment("name", 60), await bus.increment("name", 60)]).toEqual([1, 1, 2]);
  expect((await Promise.all(Array.from({ length: 20 }, () => bus.increment("together", 60)))).toSorted((a, b) => a - b)).toEqual(Array.from({ length: 20 }, (_, index) => index + 1));
});

it("passes webhooks, answers and suspensions between instances", async () => {
  const server = await startPostgres();
  const [gateway, sender, operator] = [await connect(server), await connect(server), await connect(server)];
  const webhook = { address: "address", method: "POST", query: "", headers: [], body: "x".repeat(1_400_000) };
  const deliveries = new Deliveries(sender, () => {});
  expect(await deliveries.send(webhook)).toBe("disconnected");
  await gateway.subscribe(["address:address"], (line) => {
    const { id, body } = JSON.parse(line);
    void new Deliveries(gateway, () => {}).answer(id, { status: 200, headers: [], body });
  });
  expect(await deliveries.send(webhook)).toEqual({ status: 200, headers: [], body: webhook.body });

  const account = { account: "dana", githubId: 4 };
  const suspended = vi.fn();
  await gateway.subscribe(new Suspensions(gateway).topicsOf(account), suspended);
  await new Suspensions(operator).add({ account: "dana" });
  await vi.waitFor(() => expect(suspended).toHaveBeenCalled());
  const restarted = await connect(server);
  expect(await new Suspensions(restarted).has(account)).toBe(true);
  await new Suspensions(restarted).remove(account);
  expect(await new Suspensions(sender).has(account)).toBe(false);
});
