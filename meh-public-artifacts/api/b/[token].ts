import type { IncomingMessage, ServerResponse } from "node:http";
import { BLOB_CACHE_MAX_AGE_SECONDS, TTL_MS, blobPathname } from "../../src/core.ts";
import { isValidToken } from "../../src/crypto.ts";
import { createVercelBlobStore } from "../../src/stores/vercel_blob.ts";

export default async function handler(req: IncomingMessage, res: ServerResponse) {
  if (req.method !== "GET" && req.method !== "HEAD") {
    res.statusCode = 405;
    res.end("Method not allowed");
    return;
  }
  const url = new URL(req.url ?? "/", "http://localhost");
  const rawParam = url.searchParams.get("token") ?? url.pathname.split("/").pop() ?? "";
  const rawToken = rawParam === "[token]" ? "" : rawParam.replace(/\.bin$/, "");
  if (!isValidToken(rawToken)) {
    res.statusCode = 404;
    res.end("Not found");
    return;
  }
  const store = createVercelBlobStore();
  const existing = await store.head(blobPathname(rawToken));
  if (!existing || existing.uploadedAt.getTime() + TTL_MS <= Date.now()) {
    res.statusCode = 404;
    res.setHeader("Cache-Control", "no-store");
    res.end("Not found");
    return;
  }
  res.statusCode = 302;
  res.setHeader("Location", existing.url);
  res.setHeader(
    "Cache-Control",
    `public, max-age=${BLOB_CACHE_MAX_AGE_SECONDS}, s-maxage=${BLOB_CACHE_MAX_AGE_SECONDS}`,
  );
  res.end();
}
