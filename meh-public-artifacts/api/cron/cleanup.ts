import type { IncomingMessage, ServerResponse } from "node:http";
import { configFromEnv, handleCleanup } from "../../src/core.ts";
import { createVercelBlobStore } from "../../src/stores/vercel_blob.ts";

export default async function handler(req: IncomingMessage, res: ServerResponse) {
  if (req.method !== "GET" && req.method !== "POST") {
    res.statusCode = 405;
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify({ error: "Method not allowed" }));
    return;
  }
  try {
    const reply = await handleCleanup(
      createVercelBlobStore(),
      configFromEnv(process.env),
      req.headers,
    );
    res.statusCode = reply.status;
    res.setHeader("Content-Type", "application/json");
    for (const [k, v] of Object.entries(reply.headers ?? {})) res.setHeader(k, v);
    res.end(JSON.stringify(reply.body));
  } catch (err) {
    console.error("cleanup_error", err);
    res.statusCode = 500;
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify({ error: "Internal server error" }));
  }
}
