import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { flush } from "@sentry/node";

export interface Item {
  type: string;
  payload: any;
}

export interface FakeSentry {
  dsn: string;
  bodies: string[];
  behavior: "answers" | "refuses" | "hangs";
  items(type?: string): Item[];
  reset(): Promise<void>;
  close(): void;
}

export async function fakeSentry(): Promise<FakeSentry> {
  const server = createServer((incoming, outgoing) => {
    let body = "";
    incoming.setEncoding("utf8");
    incoming.on("data", (chunk) => (body += chunk));
    incoming.on("end", () => {
      sentry.bodies.push(`${incoming.method} ${incoming.url} ${JSON.stringify(incoming.headers)}\n${body}`);
      if (sentry.behavior === "hangs") return;
      outgoing.writeHead(sentry.behavior === "refuses" ? 500 : 200).end("{}");
    });
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  const sentry: FakeSentry = {
    dsn: `http://publickey@127.0.0.1:${(server.address() as AddressInfo).port}/42`,
    bodies: [],
    behavior: "answers",
    items: (type) =>
      sentry.bodies
        .flatMap((body) => {
          const [, , ...lines] = body.split("\n").filter(Boolean);
          const parsed = lines.map((line) => JSON.parse(line));
          return parsed.flatMap((header, at): Item[] => (at % 2 ? [] : [{ type: header.type, payload: parsed[at + 1] }]));
        })
        .filter((item) => !type || item.type === type),
    reset: async () => {
      sentry.behavior = "answers";
      server.closeAllConnections();
      await flush();
      sentry.bodies = [];
    },
    close: () => {
      server.closeAllConnections();
      server.close();
    },
  };
  return sentry;
}
