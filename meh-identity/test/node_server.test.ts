import { once } from "node:events";
import { request } from "node:http";
import type { AddressInfo } from "node:net";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { nodeServer } from "../src/node_server.ts";

const server = nodeServer("http://localhost");
beforeAll(() => once(server.listen(0, "127.0.0.1"), "listening"));
afterAll(() => void server.close());

async function statusOf(path: string): Promise<number | undefined> {
  const asked = request({ host: "127.0.0.1", port: (server.address() as AddressInfo).port, path }).end();
  const [answer] = await once(asked, "response");
  answer.resume();
  return answer.statusCode;
}

it("answers a URL it can't read, and goes on", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  expect(await statusOf("//")).toBe(500);
  expect(await statusOf("/nothing-here")).toBe(503);
});
