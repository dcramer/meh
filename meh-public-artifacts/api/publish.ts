import type { IncomingMessage, ServerResponse } from "node:http";
import { configFromEnv, handlePublish, readBoundedBody } from "../src/core.ts";
import { ValidationError } from "../src/gzip.ts";
import { createVercelBlobStore } from "../src/stores/vercel_blob.ts";

export const config = {
  api: {
    bodyParser: false,
  },
};

export default async function handler(req: IncomingMessage, res: ServerResponse) {
  if (req.method !== "POST") {
    res.statusCode = 405;
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify({ error: "Method not allowed" }));
    return;
  }
  try {
    const raw = await readBoundedBody(req);
    const reply = await handlePublish(
      createVercelBlobStore(),
      configFromEnv(process.env),
      raw,
      req.headers,
    );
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
    console.error("publish_error", err);
    res.statusCode = 500;
    res.setHeader("Content-Type", "application/json");
    res.end(JSON.stringify({ error: "Internal server error" }));
  }
}
