import { createServer, type AddressInfo, type Socket } from "node:net";
import { expect, it, vi } from "vitest";
import { postgresNotifications } from "../src/buses/notifications.ts";
import { HEARTBEAT_MS } from "../src/buses/postgres.ts";
import { postgres } from "../src/database.ts";

const packet = (type: string, body = Buffer.alloc(0)) => {
  const head = Buffer.alloc(5);
  head.write(type);
  head.writeInt32BE(body.length + 4, 1);
  return Buffer.concat([head, body]);
};
const READY = packet("Z", Buffer.from("I"));
const SIGNED_IN = Buffer.concat([packet("R", Buffer.alloc(4)), READY]);
const DONE = Buffer.concat([packet("C", Buffer.from("OK\0")), READY]);
const NOTIFIED = packet("A", Buffer.concat([Buffer.alloc(4), Buffer.from("channel_one\0\0")]));
const REFUSED = Buffer.concat([packet("E", Buffer.from("SERROR\0C42501\0Mpermission denied\0\0")), READY]);

it("listens on a connection of its own, and says when that's lost", async () => {
  const statements: string[] = [];
  const sockets: Socket[] = [];
  let answer = DONE;
  const server = createServer((socket) => {
    sockets.push(socket);
    socket.once("data", () => {
      socket.write(SIGNED_IN);
      socket.on("data", (data) => {
        if (data.toString("latin1", 0, 1) !== "Q") return;
        statements.push(data.toString("utf8", 5, data.length - 1));
        socket.write(answer);
      });
    });
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  const listen = postgresNotifications(`postgres://meh:meh@127.0.0.1:${(server.address() as AddressInfo).port}/meh`);
  const handlers = { onNotification: vi.fn(), onLost: vi.fn() };
  const client = await listen("channel_one", handlers);
  await client.check();
  expect(statements).toEqual(["LISTEN channel_one", "SELECT 1"]);
  sockets[0]!.write(NOTIFIED);
  await vi.waitFor(() => expect(handlers.onNotification).toHaveBeenCalledOnce());
  expect(handlers.onLost).not.toHaveBeenCalled();
  sockets[0]!.destroy();
  await vi.waitFor(() => expect(handlers.onLost).toHaveBeenCalled());
  await expect(client.check()).rejects.toThrow();

  answer = REFUSED;
  await expect(listen("channel_two", handlers)).rejects.toThrow();
  await vi.waitFor(() => expect(sockets[1]!.destroyed).toBe(true));
  server.close();
});

it("gives up on a pooled connection that went silent, and doesn't use it again", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const sockets: Socket[] = [];
  const asked = Promise.withResolvers<void>();
  const server = createServer((socket) => {
    sockets.push(socket);
    const isSilent = sockets.length === 1;
    socket.once("data", () => {
      socket.write(SIGNED_IN);
      socket.on("data", () => (isSilent ? asked.resolve() : socket.write(DONE)));
    });
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  const database = postgres(`postgres://meh:meh@127.0.0.1:${(server.address() as AddressInfo).port}/meh`);
  const failed = expect(database.query("SELECT 1")).rejects.toThrow("Query read timeout");
  await asked.promise;
  await vi.advanceTimersByTimeAsync(5000);
  await failed;
  await vi.waitFor(() => expect(sockets[0]!.destroyed).toBe(true));
  await database.query("SELECT 2");
  expect(sockets).toHaveLength(2);
  vi.useRealTimers();
  await database.close();
  server.close();
});

it("closes idle connections between heartbeats, so they don't keep an idle instance awake", async () => {
  let idleMs = Infinity;
  await postgres("postgres://127.0.0.1/meh", (pool) => (idleMs = pool.options.idleTimeoutMillis ?? Infinity)).close();
  expect(idleMs).toBeLessThan(HEARTBEAT_MS / 2);
});
