import { BlobAlreadyExistsError, type BlobStore, type ListPage, type PutOptions, type StoredBlob } from "../store.ts";

interface Entry {
  body: Uint8Array;
  contentType: string;
  uploadedAt: Date;
}

export function createMemoryBlobStore(now: () => number = () => Date.now()): BlobStore & {
  setUploadedAt(pathname: string, date: Date): void;
  size(): number;
} {
  const map = new Map<string, Entry>();

  return {
    async put(pathname: string, body: Uint8Array, options: PutOptions): Promise<StoredBlob> {
      if (!options.allowOverwrite && map.has(pathname)) {
        throw new BlobAlreadyExistsError(pathname);
      }
      const copy = new Uint8Array(body);
      const uploadedAt = new Date(now());
      map.set(pathname, { body: copy, contentType: options.contentType, uploadedAt });
      return { pathname, url: pathname, size: copy.byteLength, uploadedAt };
    },

    async head(pathname: string): Promise<StoredBlob | null> {
      const entry = map.get(pathname);
      if (!entry) return null;
      return {
        pathname,
        url: pathname,
        size: entry.body.byteLength,
        uploadedAt: entry.uploadedAt,
      };
    },

    async get(pathname: string) {
      const entry = map.get(pathname);
      if (!entry) return null;
      return {
        body: new Uint8Array(entry.body),
        contentType: entry.contentType,
        uploadedAt: entry.uploadedAt,
      };
    },

    async del(pathnames: string[]): Promise<void> {
      for (const p of pathnames) map.delete(p);
    },

    async list(options: { prefix: string; cursor?: string; limit?: number }): Promise<ListPage> {
      const limit = options.limit ?? 1000;
      const offset = options.cursor ? Number.parseInt(options.cursor, 10) || 0 : 0;
      const matching: StoredBlob[] = [];
      for (const [pathname, entry] of map.entries()) {
        if (!pathname.startsWith(options.prefix)) continue;
        matching.push({
          pathname,
          url: pathname,
          size: entry.body.byteLength,
          uploadedAt: entry.uploadedAt,
        });
      }
      const slice = matching.slice(offset, offset + limit);
      const hasMore = offset + slice.length < matching.length;
      return {
        blobs: slice,
        hasMore,
        cursor: hasMore ? String(offset + slice.length) : undefined,
      };
    },

    setUploadedAt(pathname: string, date: Date) {
      const entry = map.get(pathname);
      if (entry) entry.uploadedAt = date;
    },

    size() {
      return map.size;
    },
  };
}
