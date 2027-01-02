import { AsyncLocalStorage } from "node:async_hooks";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";

const requests = new AsyncLocalStorage<{ waitUntil(work: Promise<unknown>): void }>();
Object.assign(globalThis, { [Symbol.for("@vercel/request-context")]: { get: () => requests.getStore() } });
const { default: api } = await import("../api/index.ts");

const server = createServer((incoming, outgoing) => {
  const work: Promise<unknown>[] = [];
  requests.run({ waitUntil: (its) => void work.push(its) }, async () => {
    const response = await api.fetch(new Request(`https://example.com${incoming.url}`));
    outgoing.writeHead(response.status).end(await response.text());
  });
  outgoing.once("close", async () => {
    await new Promise(setImmediate);
    await Promise.all(work);
    process.kill(process.pid, "SIGKILL");
  });
});
server.listen(0, "127.0.0.1", async () => void (await fetch(`http://127.0.0.1:${(server.address() as AddressInfo).port}${process.argv[2]}`).catch(() => undefined)));
