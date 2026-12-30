import type { IncomingMessage, ServerResponse } from "node:http";
import { configFromEnv, handleDelete, handleUpdate, readBoundedBody } from "../../src/core.ts";
import { ValidationError } from "../../src/gzip.ts";
import { createVercelBlobStore } from "../../src/stores/vercel_blob.ts";

export const config = {
  api: {
    bodyParser: false,
  },
};

function tokenFromUrl(url: string | undefined): string {
  if (!url) return "";
  const parsed = new URL(url, "https://local.invalid");
  const fromQuery = parsed.searchParams.get("token");
  if (fromQuery) return fromQuery;
  const parts = parsed.pathname.split("/").filter(Boolean);
  const last = parts[parts.length - 1] ?? "";
  return last === "[token]" ? "" : last;
}

export default async function handler(req: IncomingMessage, res: ServerResponse) {
  const token = tokenFromUrl(req.url);
  const store = createVercelBlobStore();
  const cfg = configFromEnv(process.env);
  try {
    let reply;
    if (req.method === "PUT") {
      const raw = await readBoundedBody(req);
      reply = await handleUpdate(store, cfg, token, raw, req.headers);
    } else if (req.method === "DELETE") {
      reply = await handleDelete(store, cfg, token, req.headers);
    } else {
      res.statusCode = 405;
      res.setHeader("Content-Type", "application/json");
      res.end(JSON.stringify({ error: "Method not allowed" }));
      return;
    }
    res.statusCode = reply.status;
    res.setHeader("Content-Type", "application/json");
    for (const [k, v] of Object.entries(reply.headers ?? {})) res.setHeader(k, v);
    res.end(JSON.stringify(reply.body));
  } catch (err) {
    if (err instanceof ValidationError) {
      res.statusCode = err.status;
      res.setHeader("Content-Type", "application/json");
      res.end(JSON.stringify({ error: err.message }));
      return;
    }
    console.error("publish_token_error", err);
    res.statusCode = 500;
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify({ error: "Internal server error" }));
  }
}
