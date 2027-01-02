import { readFile } from "node:fs/promises";
import { createServer, type Server } from "node:http";
import { join } from "node:path";
import { Readable } from "node:stream";
import type { ReadableStream } from "node:stream/web";
import { configFromEnv } from "./config.ts";
import { pgliteDatabase } from "./pglite_database.ts";
import { PublishingService, routeOf, UNTRACED_ROUTES } from "./service.ts";
import { fsBlobStore } from "./stores/fs.ts";
import { captureError, startTelemetry, traceRequest } from "./telemetry.ts";

interface VercelConfig {
  redirects: { source: string; destination: string; statusCode: number }[];
  headers: { source: string; headers: { key: string; value: string }[] }[];
}

const ROOT = join(import.meta.dirname, "..");
const SERVICE_PATH = /^\/(?:api|admin|b)\//;
const STATIC_FILES: Record<string, string> = {
  "/viewer.html": "text/html; charset=utf-8",
  "/viewer.js": "text/javascript; charset=utf-8",
  "/viewer.css": "text/css; charset=utf-8",
  "/sandbox.html": "text/html; charset=utf-8",
  "/robots.txt": "text/plain; charset=utf-8",
};

export interface SiteOptions {
  service: PublishingService;
  takesReports: boolean;
}

export async function siteServer({ service, takesReports }: SiteOptions): Promise<Server> {
  const vercel = JSON.parse(await readFile(join(ROOT, "vercel.json"), "utf8")) as VercelConfig;
  const headersOf = (path: string): [string, string][] =>
    vercel.headers
      .filter(({ source }) => new RegExp(`^${source}$`).test(path))
      .flatMap(({ headers }) => headers.map(({ key, value }): [string, string] => [key, value]));

  const answer = async (request: Request, path: string): Promise<Response> => {
    if (SERVICE_PATH.test(path)) return traceRequest(request, routeOf(request), () => service.handle(request));
    if (request.method !== "GET" && request.method !== "HEAD") return new Response("Not found", { status: 404 });
    const redirect = vercel.redirects.find(({ source }) => source === path);
    if (redirect) return new Response(null, { status: redirect.statusCode, headers: { Location: redirect.destination } });
    if (path === "/config.json") return Response.json({ sandboxOrigin: "", takesReports });
    const file = /^\/s\/[^/]+$/.test(path) ? "/viewer.html" : path;
    const type = STATIC_FILES[file];
    return type ? new Response(await readFile(join(ROOT, "public", file)), { headers: { "Content-Type": type } }) : new Response("Not found", { status: 404 });
  };

  return createServer(async (incoming, outgoing) => {
    let request: Request | undefined;
    try {
      const url = new URL(incoming.url ?? "/", "http://localhost");
      const hasBody = incoming.method !== "GET" && incoming.method !== "HEAD";
      request = new Request(url, {
        method: incoming.method,
        headers: Object.entries(incoming.headers).map(([name, value]): [string, string] => [name, String(value)]),
        ...(hasBody ? { body: Readable.toWeb(incoming) as ReadableStream<Uint8Array>, duplex: "half" } : {}),
      } as RequestInit);
      const response = await answer(request, url.pathname);
      for (const [key, value] of headersOf(url.pathname)) response.headers.set(key, value);
      outgoing.writeHead(response.status, Object.fromEntries(response.headers));
      outgoing.end(Buffer.from(await response.arrayBuffer()));
    } catch (error) {
      console.error("request_failed", error);
      if (request) captureError("request_failed", error);
      outgoing.writeHead(500).end();
    }
  });
}

if (import.meta.main) {
  const port = Number(process.env.PORT ?? "8788");
  const address = process.env.ADDRESS ?? "127.0.0.1";
  const folder = process.env.DATA_FOLDER ?? join(process.cwd(), "data");
  await startTelemetry(process.env, UNTRACED_ROUTES);
  const config = configFromEnv(process.env);
  const service = await PublishingService.start({ config, database: await pgliteDatabase(join(folder, "database")), store: fsBlobStore(folder) });
  (await siteServer({ service, takesReports: config.reportsTo !== undefined })).listen(port, address, () => console.log(`meh-public-artifacts at http://${address}:${port}`));
}
