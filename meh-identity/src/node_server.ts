import { createServer, type Server } from "node:http";
import { Readable } from "node:stream";
import type { ReadableStream } from "node:stream/web";
import api from "../api/index.ts";

export function nodeServer(publicUrl: string): Server {
  return createServer(async (incoming, outgoing) => {
    try {
      const hasBody = incoming.method !== "GET" && incoming.method !== "HEAD";
      const request = new Request(new URL(incoming.url ?? "/", publicUrl), {
        method: incoming.method,
        headers: Object.entries(incoming.headers).map(([name, value]): [string, string] => [name, String(value)]),
        ...(hasBody ? { body: Readable.toWeb(incoming) as ReadableStream<Uint8Array>, duplex: "half" } : {}),
      } as RequestInit);
      const response = await api.fetch(request);
      outgoing.writeHead(response.status, Object.fromEntries(response.headers));
      outgoing.end(Buffer.from(await response.arrayBuffer()));
    } catch (error) {
      console.error("request_failed", error);
      outgoing.writeHead(500).end();
    }
  });
}

if (import.meta.main) {
  const port = Number(process.env.PORT ?? "8789");
  const publicUrl = process.env.PUBLIC_URL ?? `http://127.0.0.1:${port}`;
  nodeServer(publicUrl).listen(port, "127.0.0.1", () => console.log(`meh-identity at ${publicUrl}`));
}
