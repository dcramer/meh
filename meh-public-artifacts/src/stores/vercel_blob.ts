import { randomBytes } from "node:crypto";
import { BlobError, BlobNotFoundError, del, head, list, put } from "@vercel/blob";
import {
  BlobAlreadyExistsError,
  type BlobStore,
  type ListPage,
  type PutOptions,
  type StoredBlob,
  type StoredBlobBody,
} from "../store.ts";

const BLOB_FETCH_TIMEOUT_MS = 15_000;

function isBlobAlreadyExistsError(err: unknown): boolean {
  if (err instanceof BlobError) {
    return /already exists/i.test(err.message);
  }
  return (
    err !== null &&
    typeof err === "object" &&
    "name" in err &&
    err.name === "BlobError" &&
    "message" in err &&
    typeof err.message === "string" &&
    /already exists/i.test(err.message)
  );
}

export function createVercelBlobStore(): BlobStore {
  return {
    async put(pathname: string, body: Uint8Array, options: PutOptions): Promise<StoredBlob> {
      try {
        const result = await put(pathname, Buffer.from(body), {
          access: "public",
          addRandomSuffix: false,
          allowOverwrite: options.allowOverwrite,
          contentType: options.contentType,
          cacheControlMaxAge: options.cacheControlMaxAge,
        });
        return {
          pathname: result.pathname,
          url: result.url,
          size: body.byteLength,
          uploadedAt: new Date(),
        };
      } catch (err) {
        if (!options.allowOverwrite && isBlobAlreadyExistsError(err)) {
          throw new BlobAlreadyExistsError(pathname);
        }
        throw err;
      }
    },

    async head(pathname: string): Promise<StoredBlob | null> {
      try {
        const result = await head(pathname);
        return {
          pathname: result.pathname,
          url: result.url,
          size: result.size,
          uploadedAt: result.uploadedAt,
        };
      } catch (err) {
        if (err instanceof BlobNotFoundError) {
          return null;
        }
        if (err && typeof err === "object" && "name" in err && err.name === "BlobNotFoundError") {
          return null;
        }
        if (err instanceof Error && /(not found|does not exist)/i.test(err.message)) {
          return null;
        }
        throw err;
      }
    },

    async get(pathname: string, known?: StoredBlob): Promise<StoredBlobBody | null> {
      const meta = known ?? (await this.head(pathname));
      if (!meta) return null;
      const fetchUrl = new URL(meta.url);
      fetchUrl.searchParams.set("_v", `${meta.uploadedAt.getTime()}-${randomBytes(4).toString("hex")}`);
      const res = await fetch(fetchUrl, {
        cache: "no-store",
        headers: { "Cache-Control": "no-cache" },
        signal: AbortSignal.timeout(BLOB_FETCH_TIMEOUT_MS),
      });
      if (res.status === 404) return null;
      if (!res.ok) {
        throw new Error(`Failed to fetch blob ${pathname}: HTTP ${res.status}`);
      }
      const body = new Uint8Array(await res.arrayBuffer());
      return {
        body,
        contentType: res.headers.get("content-type") ?? "application/octet-stream",
        uploadedAt: meta.uploadedAt,
      };
    },

    async del(urls: string[]): Promise<void> {
      if (urls.length === 0) return;
      await del(urls);
    },

    async list(options: { prefix: string; cursor?: string; limit?: number }): Promise<ListPage> {
      const result = await list({
        prefix: options.prefix,
        cursor: options.cursor,
        limit: options.limit,
      });
      return {
        blobs: result.blobs.map((b) => ({
          pathname: b.pathname,
          url: b.url,
          size: b.size,
          uploadedAt: b.uploadedAt,
        })),
        cursor: result.cursor,
        hasMore: result.hasMore,
      };
    },
  };
}
