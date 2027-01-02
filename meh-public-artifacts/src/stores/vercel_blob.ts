import { BlobNotFoundError, del, head, list, put } from "@vercel/blob";
import type { BlobStore } from "../store.ts";
import { ReportableError } from "../telemetry.ts";

const LONGEST_MS = 15_000;
const SHORTEST_CACHE_SECONDS = 60;
const PAGE = 1000;

async function unlessMissing<T>(run: Promise<T>): Promise<T | undefined> {
  try {
    return await run;
  } catch (error) {
    if (error instanceof BlobNotFoundError) return undefined;
    throw error;
  }
}

export function vercelBlobStore(): BlobStore {
  return {
    async put(path, body) {
      await put(path, Buffer.from(body), {
        access: "public",
        addRandomSuffix: false,
        allowOverwrite: false,
        contentType: "application/octet-stream",
        cacheControlMaxAge: SHORTEST_CACHE_SECONDS,
        abortSignal: AbortSignal.timeout(LONGEST_MS),
      });
    },
    async get(path) {
      const found = await unlessMissing(head(path));
      if (!found) return undefined;
      const response = await fetch(found.url, { cache: "no-store", signal: AbortSignal.timeout(LONGEST_MS) });
      if (response.status === 404) return undefined;
      if (!response.ok) throw new ReportableError(`The blob store answered ${response.status}`);
      return new Uint8Array(await response.arrayBuffer());
    },
    async head(path) {
      const found = await unlessMissing(head(path));
      return found && { path: found.pathname, uploadedAt: found.uploadedAt };
    },
    async delete(paths) {
      if (paths.length) await del(paths);
    },
    async list(prefix, cursor) {
      const page = await list({ prefix, limit: PAGE, ...(cursor ? { cursor } : {}) });
      return {
        blobs: page.blobs.map((blob) => ({ path: blob.pathname, uploadedAt: blob.uploadedAt })),
        ...(page.hasMore && page.cursor ? { cursor: page.cursor } : {}),
      };
    },
  };
}
