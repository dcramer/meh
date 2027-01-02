import { createServer, type AddressInfo } from "node:net";
import { expect, test } from "vitest";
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
const ENDED = packet("E", Buffer.from("SFATAL\0C25P03\0Mterminating connection due to idle-in-transaction timeout\0\0"));

test("a session that the database ends in a transaction fails that transaction only", async () => {
  const statements: string[] = [];
  const closed = Promise.withResolvers<void>();
  const server = createServer((socket) => {
    socket.once("data", () => {
      socket.write(SIGNED_IN);
      socket.on("data", (data) => {
        if (data.toString("latin1", 0, 1) !== "Q") return;
        statements.push(data.toString("utf8", 5, data.length - 1));
        if (statements.length > 1) return socket.write(DONE);
        socket.on("close", () => closed.resolve());
        socket.end(Buffer.concat([DONE, ENDED]));
      });
    });
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const database = postgres(`postgres://meh:meh@127.0.0.1:${(server.address() as AddressInfo).port}/meh`);

  await expect(
    database.transaction(async (query) => {
      await closed.promise;
      await query("SELECT 1");
    }),
  ).rejects.toThrow();
  await database.query("SELECT 2");

  expect(statements[0]).toMatch(/^BEGIN; SET LOCAL statement_timeout = 10000; SET LOCAL idle_in_transaction_session_timeout = 10000$/);
  expect(statements.slice(1)).toEqual([statements[0], "SELECT 2", "COMMIT"]);
  await database.close();
  server.close();
});
