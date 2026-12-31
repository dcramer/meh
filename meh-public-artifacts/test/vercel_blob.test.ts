import { gzipSync } from "node:zlib";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { IDEMPOTENT_HEADER, handleDelete, handlePublish, type ServiceConfig } from "../src/core.ts";
import { BlobAlreadyExistsError } from "../src/store.ts";

interface MockBlobRecord {
  pathname: string;
  url: string;
  body: Uint8Array;
  uploadedAt: Date;
}

const mockBlobs = new Map<string, MockBlobRecord>();
let headCalls = 0;

vi.mock("@vercel/blob", () => {
  class BlobError extends Error {
    constructor(message: string) {
      super(`Vercel Blob: ${message}`);
    }
  }
  class BlobNotFoundError extends BlobError {
    constructor() {
      super("The requested blob does not exist");
      this.name = "BlobNotFoundError";
    }
  }
  return {
    BlobError,
    BlobNotFoundError,
    put: vi.fn(async (pathname: string, body: Buffer, options: { allowOverwrite?: boolean }) => {
      if (pathname === "v1/fail-access.bin") {
        throw new BlobError("Access denied, please provide a valid token for this resource.");
      }
      if (pathname === "v1/fail-generic.bin") {
        throw new Error("unrelated error that says already exists");
      }
      if (!options.allowOverwrite && mockBlobs.has(pathname)) {
        throw new BlobError(
          "This blob already exists, use `allowOverwrite: true` if you want to overwrite it. Or `addRandomSuffix: true` to generate a unique filename.",
        );
      }
      const url = `https://store.public.blob.vercel-storage.com/${pathname}`;
      mockBlobs.set(pathname, {
        pathname,
        url,
        body: new Uint8Array(body),
        uploadedAt: new Date(),
      });
      return {
        pathname,
        url,
        downloadUrl: `${url}?download=1`,
        contentType: "application/octet-stream",
        contentDisposition: "inline",
      };
    }),
    head: vi.fn(async (pathname: string) => {
      headCalls++;
      const rec = mockBlobs.get(pathname);
      if (!rec) throw new BlobNotFoundError();
      return {
        pathname: rec.pathname,
        url: rec.url,
        downloadUrl: `${rec.url}?download=1`,
        size: rec.body.byteLength,
        uploadedAt: rec.uploadedAt,
        contentType: "application/octet-stream",
        contentDisposition: "inline",
        cacheControl: "public, max-age=60",
      };
    }),
    del: vi.fn(async (urlsOrPathnames: string[]) => {
      for (const item of urlsOrPathnames) {
        const pathname = item.startsWith("https://") ? new URL(item).pathname.slice(1) : item;
        mockBlobs.delete(pathname);
      }
    }),
    list: vi.fn(async () => ({ blobs: [], hasMore: false })),
  };
});

import { createVercelBlobStore } from "../src/stores/vercel_blob.ts";

const CFG: ServiceConfig = {
  publicUrl: "https://mehusercontent.com",
  serverSecret: "test-server-secret-0123456789abcdef",
  cronSecret: "test-cron-secret-0123456789abcdef",
  closed: false,
};

function gz(html: string): Uint8Array {
  return new Uint8Array(gzipSync(Buffer.from(html, "utf8")));
}

describe("vercel_blob store idempotency", () => {
  const originalFetch = globalThis.fetch;
  let fetchedUrls: string[] = [];

  beforeEach(() => {
    mockBlobs.clear();
    headCalls = 0;
    fetchedUrls = [];
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const urlStr = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      fetchedUrls.push(urlStr);
      const parsed = new URL(urlStr);
      const pathname = parsed.pathname.slice(1);
      const rec = mockBlobs.get(pathname);
      if (!rec) return new Response("Not found", { status: 404 });
      return new Response(Buffer.from(rec.body), {
        status: 200,
        headers: { "content-type": "application/octet-stream" },
      });
    }) as typeof fetch;
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
  });

  it("maps allowOverwrite: false collision to BlobAlreadyExistsError and supports full idempotent lifecycle", async () => {
    const store = createVercelBlobStore();
    const key = "vercel-idempotency-key-0123456789";
    const p1 = gz("<!doctype html><html><body>vercel-v1-aaaa</body></html>");
    const p1SameSize = gz("<!doctype html><html><body>vercel-v1-bbbb</body></html>");
    expect(p1.byteLength).toBe(p1SameSize.byteLength);

    await store.put("v1/direct.bin", p1, {
      contentType: "application/octet-stream",
      cacheControlMaxAge: 60,
      allowOverwrite: false,
    });
    await expect(
      store.put("v1/direct.bin", p1, {
        contentType: "application/octet-stream",
        cacheControlMaxAge: 60,
        allowOverwrite: false,
      }),
    ).rejects.toBeInstanceOf(BlobAlreadyExistsError);
    await store.del(["v1/direct.bin"]);

    const first = await handlePublish(store, CFG, p1, { "Idempotency-Key": key });
    expect(first.status).toBe(201);
    expect(first.headers?.[IDEMPOTENT_HEADER]).toBe("1");
    expect(headCalls).toBe(0);
    expect(fetchedUrls).toHaveLength(0);
    const b1 = first.body as { token: string; manage_token: string; url: string };

    const retry = await handlePublish(store, CFG, p1, { "Idempotency-Key": key });
    expect(retry.status).toBe(200);
    expect(retry.headers?.[IDEMPOTENT_HEADER]).toBe("1");
    expect((retry.body as { token: string; manage_token: string; url: string }).token).toBe(b1.token);
    expect((retry.body as { manage_token: string }).manage_token).toBe(b1.manage_token);
    expect((retry.body as { url: string }).url).toBe(b1.url);
    expect(headCalls).toBe(1);
    expect(fetchedUrls).toHaveLength(1);
    expect(new URL(fetchedUrls[0]!).searchParams.has("_v")).toBe(true);

    const conflict = await handlePublish(store, CFG, p1SameSize, { "Idempotency-Key": key });
    expect(conflict.status).toBe(409);

    const del = await handleDelete(store, CFG, b1.token, {
      authorization: `Bearer ${b1.manage_token}`,
    });
    expect(del.status).toBe(200);
    expect(mockBlobs.size).toBe(0);

    const repub = await handlePublish(store, CFG, p1SameSize, { "Idempotency-Key": key });
    expect(repub.status).toBe(201);
    expect((repub.body as { token: string }).token).toBe(b1.token);

    await expect(
      store.put("v1/fail-access.bin", p1, {
        contentType: "application/octet-stream",
        cacheControlMaxAge: 60,
        allowOverwrite: false,
      }),
    ).rejects.not.toBeInstanceOf(BlobAlreadyExistsError);
    await expect(
      store.put("v1/fail-generic.bin", p1, {
        contentType: "application/octet-stream",
        cacheControlMaxAge: 60,
        allowOverwrite: false,
      }),
    ).rejects.not.toBeInstanceOf(BlobAlreadyExistsError);
  });
});
