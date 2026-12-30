import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import {
  BLOB_CACHE_MAX_AGE_SECONDS,
  TTL_MS,
  blobPathname,
  configFromEnv,
  handleCleanup,
  handleDelete,
  handlePublish,
  handleUpdate,
  readBoundedBody,
  type ServiceConfig,
} from "./core.ts";
import { isValidToken } from "./crypto.ts";
import { ValidationError } from "./gzip.ts";
import type { BlobStore } from "./store.ts";
import { createFsBlobStore } from "./stores/fs.ts";

export const MAIN_SITE_URL = "https://meh.tools/";

const VIEWER_CSP =
  "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; frame-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";
const SANDBOX_CSP =
  "sandbox allow-scripts allow-forms; default-src 'none'; script-src 'unsafe-inline' 'wasm-unsafe-eval' data: blob:; style-src 'unsafe-inline' data: blob:; img-src data: blob:; media-src data: blob:; font-src data:; connect-src 'none'; worker-src 'none'; frame-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'";

const STATIC_FILES: Record<string, { file: string; mime: string; csp?: string }> = {
  "/viewer.html": { file: "viewer.html", mime: "text/html; charset=utf-8", csp: VIEWER_CSP },
  "/viewer.js": { file: "viewer.js", mime: "text/javascript; charset=utf-8" },
  "/viewer.css": { file: "viewer.css", mime: "text/css; charset=utf-8" },
  "/sandbox.html": { file: "sandbox.html", mime: "text/html; charset=utf-8", csp: SANDBOX_CSP },
  "/robots.txt": { file: "robots.txt", mime: "text/plain; charset=utf-8" },
};

export function createNodeHandler(store: BlobStore, config: ServiceConfig, publicDir: string) {
  return async (req: IncomingMessage, res: ServerResponse) => {
    const url = new URL(req.url ?? "/", "http://localhost");
    const pathname = url.pathname;

    res.setHeader("X-Content-Type-Options", "nosniff");
    res.setHeader("Referrer-Policy", "no-referrer");
    res.setHeader("X-Robots-Tag", "noindex, nofollow, noarchive");

    try {
      if ((pathname === "/" || pathname === "/index.html") && (req.method === "GET" || req.method === "HEAD")) {
        res.statusCode = 302;
        res.setHeader("Location", MAIN_SITE_URL);
        res.end();
        return;
      }

      if (pathname === "/config.json" && req.method === "GET") {
        res.statusCode = 200;
        res.setHeader("Content-Type", "application/json; charset=utf-8");
        res.end(JSON.stringify({ blobBase: "/b", sandboxOrigin: "" }));
        return;
      }

      if (pathname === "/api/publish" && req.method === "POST") {
        const raw = await readBoundedBody(req);
        return sendApi(res, await handlePublish(store, config, raw, req.headers));
      }

      if (pathname.startsWith("/api/publish/")) {
        const token = pathname.slice("/api/publish/".length);
        if (req.method === "PUT") {
          const raw = await readBoundedBody(req);
          return sendApi(res, await handleUpdate(store, config, token, raw, req.headers));
        }
        if (req.method === "DELETE") {
          return sendApi(res, await handleDelete(store, config, token, req.headers));
        }
        res.statusCode = 405;
        res.end(JSON.stringify({ error: "Method not allowed" }));
        return;
      }

      if (pathname === "/api/cron/cleanup" && (req.method === "GET" || req.method === "POST")) {
        return sendApi(res, await handleCleanup(store, config, req.headers));
      }

      if (pathname.startsWith("/b/") && req.method === "GET") {
        const rawToken = pathname.slice("/b/".length).replace(/\.bin$/, "");
        if (!isValidToken(rawToken) || !store.get) {
          res.statusCode = 404;
          res.end("Not found");
          return;
        }
        const blob = await store.get(blobPathname(rawToken));
        const now = config.now ? config.now() : Date.now();
        if (!blob || blob.uploadedAt.getTime() + TTL_MS <= now) {
          res.statusCode = 404;
          res.end("Not found");
          return;
        }
        res.statusCode = 200;
        res.setHeader("Content-Type", "application/octet-stream");
        res.setHeader("Content-Security-Policy", "default-src 'none'; sandbox");
        res.setHeader("Cache-Control", `public, max-age=${BLOB_CACHE_MAX_AGE_SECONDS}`);
        res.end(Buffer.from(blob.body));
        return;
      }

      const staticKey = pathname.startsWith("/s/") ? "/viewer.html" : pathname;
      const staticEntry = STATIC_FILES[staticKey];
      if (staticEntry && req.method === "GET") {
        const data = await readFile(join(publicDir, staticEntry.file));
        res.statusCode = 200;
        res.setHeader("Content-Type", staticEntry.mime);
        if (staticEntry.csp) res.setHeader("Content-Security-Policy", staticEntry.csp);
        if (staticKey === "/sandbox.html") res.setHeader("X-DNS-Prefetch-Control", "off");
        res.end(data);
        return;
      }

      res.statusCode = 404;
      res.setHeader("Content-Type", "text/plain; charset=utf-8");
      res.end("Not found");
    } catch (err) {
      if (err instanceof ValidationError) {
        res.statusCode = err.status;
        res.setHeader("Content-Type", "application/json");
        res.end(JSON.stringify({ error: err.message }));
        return;
      }
      console.error("node_server_error", err);
      res.statusCode = 500;
      res.setHeader("Content-Type", "application/json");
      res.end(JSON.stringify({ error: "Internal server error" }));
    }
  };
}

function sendApi(res: ServerResponse, reply: { status: number; headers?: Record<string, string>; body: unknown }) {
  res.statusCode = reply.status;
  res.setHeader("Content-Type", "application/json; charset=utf-8");
  for (const [k, v] of Object.entries(reply.headers ?? {})) res.setHeader(k, v);
  res.end(JSON.stringify(reply.body));
}

if (import.meta.main) {
  const port = Number.parseInt(process.env.PORT ?? "8788", 10);
  const address = process.env.ADDRESS ?? "127.0.0.1";
  const dataDir = process.env.DATA_FOLDER ?? join(process.cwd(), "data");
  const publicDir = join(import.meta.dirname, "..", "public");
  const config = configFromEnv(process.env);
  if (!config.serverSecret) {
    throw new Error("Set SERVER_SECRET (e.g. `openssl rand -hex 32`) before starting.");
  }
  const store = createFsBlobStore(dataDir);
  const server = createServer(createNodeHandler(store, config, publicDir));
  server.listen(port, address, () => {
    console.log(`meh-public-artifacts listening on http://${address}:${port}`);
  });
}
