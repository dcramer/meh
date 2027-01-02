import { createServer, type IncomingMessage, type Server } from "node:http";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";
import type { ReadableStream as WebStream } from "node:stream/web";
import { MemoryMessageBus } from "./buses/memory.ts";
import { connectPostgres } from "./buses/postgres.ts";
import { configFromEnv } from "./config.ts";
import { ConnectionCutError } from "./connection_stream.ts";
import { logFailure } from "./log.ts";
import { WebhookRelayService } from "./service.ts";

function bodyOf(incoming: IncomingMessage): { body: ReadableStream<Uint8Array>; drain: () => void } {
  const chunks = incoming.iterator({ destroyOnReturn: false });
  const body = new ReadableStream<Uint8Array>(
    {
      async pull(controller) {
        const { done, value } = await chunks.next();
        if (done) controller.close();
        else controller.enqueue(value);
      },
    },
    { highWaterMark: 0 },
  );
  const drain = (): void => {
    void chunks.return?.().then(
      () => incoming.resume(),
      () => {},
    );
  };
  return { body, drain };
}

const LARGEST_HEAD = 32 * 1024;
const SOCKET_TIMEOUT_MS = 60_000;

export function nodeServer(service: WebhookRelayService): Server {
  const server = createServer({ maxHeaderSize: LARGEST_HEAD }, async (incoming, outgoing) => {
    const left = new AbortController();
    outgoing.once("close", () => left.abort());
    try {
      const hasBody = incoming.method !== "GET" && incoming.method !== "HEAD";
      const { body, drain } = bodyOf(incoming);
      const request = new Request(new URL(incoming.url ?? "/", "http://localhost"), {
        method: incoming.method,
        signal: left.signal,
        headers: Object.entries(incoming.headers).map(([name, value]): [string, string] => [name, String(value)]),
        ...(hasBody ? { body, duplex: "half" } : {}),
      } as RequestInit);
      const response = await service.handle(request);
      if (left.signal.aborted) {
        await response.body?.cancel();
        return;
      }
      outgoing.writeHead(response.status, Object.fromEntries(response.headers));
      if (response.body) await pipeline(Readable.fromWeb(response.body as WebStream<Uint8Array>), outgoing);
      else outgoing.end();
      if (!incoming.complete) drain();
    } catch (error) {
      const isGone = error instanceof ConnectionCutError || (error as { code?: unknown }).code === "ERR_STREAM_PREMATURE_CLOSE";
      if (!isGone) logFailure("request_failed", error);
      if (outgoing.headersSent) outgoing.destroy();
      else outgoing.writeHead(500).end();
    }
  });
  server.timeout = SOCKET_TIMEOUT_MS;
  return server;
}

if (import.meta.main) {
  const port = Number(process.env.PORT ?? "8789");
  const address = process.env.ADDRESS ?? "127.0.0.1";
  const config = configFromEnv(process.env);
  const bus = config.database ? await connectPostgres(config.database) : new MemoryMessageBus();
  for (const signal of ["SIGTERM", "SIGINT"] as const) process.once(signal, () => void bus.close().finally(() => process.exit()));
  nodeServer(new WebhookRelayService(config, bus)).listen(port, address, () => console.log(`meh-webhook-relay at http://${address}:${port}`));
}
