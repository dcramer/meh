import { BlobNotFoundError, del, head, list, put } from "@vercel/blob";
import type { BlobStore, ListPage, PutOptions, StoredBlob } from "../store.ts";

export function createVercelBlobStore(): BlobStore {
  return {
    async put(pathname: string, body: Uint8Array, options: PutOptions): Promise<StoredBlob> {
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
