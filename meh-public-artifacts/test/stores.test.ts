import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { BlobStore } from "../src/store.ts";
import { fsBlobStore } from "../src/stores/fs.ts";
import { vercelBlobStore } from "../src/stores/vercel_blob.ts";

const remote = vi.hoisted(() => new Map<string, Uint8Array>());
const HOST = "https://store.public.blob.vercel-storage.com/";

vi.mock("@vercel/blob", async (original) => {
  const { BlobNotFoundError } = await original<typeof import("@vercel/blob")>();
  return {
    BlobNotFoundError,
    put: async (path: string, body: Uint8Array, { allowOverwrite }: { allowOverwrite: boolean }) => {
      if (remote.has(path) && !allowOverwrite) throw new Error("This blob already exists");
      remote.set(path, body);
    },
    head: async (path: string) => {
      if (!remote.has(path)) throw new BlobNotFoundError();
      return { pathname: path, url: `${HOST}${path}`, uploadedAt: new Date() };
    },
    del: async (paths: string[]) => paths.forEach((path) => remote.delete(path)),
    list: async ({ prefix }: { prefix: string }) => ({
      blobs: [...remote.keys()].filter((path) => path.startsWith(prefix)).map((pathname) => ({ pathname, url: `${HOST}${pathname}`, uploadedAt: new Date() })),
      hasMore: false,
    }),
  };
});

let folder: string;
beforeAll(async () => {
  folder = await mkdtemp(join(tmpdir(), "meh-public-artifacts-"));
  vi.stubGlobal("fetch", async (url: string) => {
    const body = remote.get(url.slice(HOST.length));
    return body ? new Response(Buffer.from(body)) : new Response(null, { status: 404 });
  });
});
afterAll(async () => {
  vi.unstubAllGlobals();
  await rm(folder, { recursive: true });
});

describe.each<[string, () => BlobStore]>([
  ["on disk", () => fsBlobStore(folder)],
  ["at Vercel", () => vercelBlobStore()],
])("a blob store %s", (_, open) => {
  it("keeps, lists and deletes blobs", async () => {
    const store = open();
    expect((await store.list("v1/")).blobs).toEqual([]);
    await store.put("v1/one.bin", Buffer.from("one"));
    await store.put("b/two.bin", Buffer.from("two"));
    expect(Buffer.from((await store.get("v1/one.bin"))!).toString()).toBe("one");
    expect((await store.head("v1/one.bin"))!.uploadedAt.getTime()).toBeGreaterThan(Date.now() - 60_000);
    expect((await store.list("v1/")).blobs.map((blob) => blob.path)).toEqual(["v1/one.bin"]);
    await store.delete(["v1/one.bin", "v1/never.bin"]);
    expect(await store.get("v1/one.bin")).toBeUndefined();
    expect(await store.head("v1/one.bin")).toBeUndefined();
  });
});

it("leaves out what a crash left behind", async () => {
  await mkdir(join(folder, "v1"), { recursive: true });
  await writeFile(join(folder, "v1/one.bin.1.tmp"), "half");
  expect((await fsBlobStore(folder).list("v1/")).blobs).toEqual([]);
});

it("keeps to its folder", async () => {
  await expect(fsBlobStore(folder).get("b/../../secret.bin")).rejects.toThrow("Invalid blob path");
});

