import { randomBytes } from "node:crypto";
import { mkdir, readdir, readFile, rename, stat, unlink, writeFile } from "node:fs/promises";
import { dirname, join, normalize } from "node:path";
import type { BlobStore, ListPage, PutOptions, StoredBlob } from "../store.ts";

export function createFsBlobStore(rootDir: string): BlobStore {
  const resolveSafe = (pathname: string): string => {
    const clean = normalize(pathname).replace(/^(\.\.[/\\])+/, "");
    if (clean.includes("..") || clean.startsWith("/")) {
      throw new Error(`Invalid blob pathname: ${pathname}`);
    }
    return join(rootDir, clean);
  };

  return {
    async put(pathname: string, body: Uint8Array, options: PutOptions): Promise<StoredBlob> {
      const target = resolveSafe(pathname);
      await mkdir(dirname(target), { recursive: true });
      if (!options.allowOverwrite) {
        try {
          await stat(target);
          throw new Error(`Blob already exists: ${pathname}`);
        } catch (err) {
          if ((err as NodeJS.ErrnoException)?.code !== "ENOENT") throw err;
        }
      }
      const tmp = `${target}.${process.pid}.${randomBytes(8).toString("hex")}.tmp`;
      await writeFile(tmp, body);
      await rename(tmp, target);
      const info = await stat(target);
      return {
        pathname,
        url: pathname,
        size: info.size,
        uploadedAt: info.mtime,
      };
    },

    async head(pathname: string): Promise<StoredBlob | null> {
      const target = resolveSafe(pathname);
      try {
        const info = await stat(target);
        return {
          pathname,
          url: pathname,
          size: info.size,
          uploadedAt: info.mtime,
        };
      } catch (err) {
        if ((err as NodeJS.ErrnoException)?.code === "ENOENT") return null;
        throw err;
      }
    },

    async get(pathname: string) {
      const target = resolveSafe(pathname);
      try {
        const [bytes, info] = await Promise.all([readFile(target), stat(target)]);
        return {
          body: new Uint8Array(bytes),
          contentType: "application/octet-stream",
          uploadedAt: info.mtime,
        };
      } catch (err) {
        if ((err as NodeJS.ErrnoException)?.code === "ENOENT") return null;
        throw err;
      }
    },

    async del(pathnames: string[]): Promise<void> {
      for (const pathname of pathnames) {
        try {
          await unlink(resolveSafe(pathname));
        } catch (err) {
          if ((err as NodeJS.ErrnoException)?.code !== "ENOENT") throw err;
        }
      }
    },

    async list(options: { prefix: string; cursor?: string; limit?: number }): Promise<ListPage> {
      const dir = resolveSafe(options.prefix);
      let names: string[];
      try {
        names = await readdir(dir);
      } catch (err) {
        if ((err as NodeJS.ErrnoException)?.code === "ENOENT") {
          return { blobs: [], hasMore: false };
        }
        throw err;
      }
      const blobs: StoredBlob[] = [];
      for (const name of names) {
        if (name.endsWith(".tmp")) continue;
        const pathname = `${options.prefix}${name}`;
        const info = await stat(join(dir, name));
        if (!info.isFile()) continue;
        blobs.push({
          pathname,
          url: pathname,
          size: info.size,
          uploadedAt: info.mtime,
        });
      }
      return { blobs, hasMore: false };
    },
  };
}
