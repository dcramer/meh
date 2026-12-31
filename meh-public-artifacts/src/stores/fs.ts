import { randomBytes } from "node:crypto";
import { link, mkdir, open, readdir, rename, stat, unlink, writeFile } from "node:fs/promises";
import { dirname, join, normalize } from "node:path";
import { BlobAlreadyExistsError, type BlobStore, type ListPage, type PutOptions, type StoredBlob } from "../store.ts";

const LINK_UNSUPPORTED_CODES = new Set(["EPERM", "ENOTSUP", "EOPNOTSUPP", "EINVAL", "EXDEV"]);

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
      const tmp = `${target}.${process.pid}.${randomBytes(8).toString("hex")}.tmp`;
      let info;
      try {
        await writeFile(tmp, body);
        info = await stat(tmp);
        if (!options.allowOverwrite) {
          try {
            await link(tmp, target);
          } catch (err) {
            const code = (err as NodeJS.ErrnoException)?.code;
            if (code === "EEXIST") {
              throw new BlobAlreadyExistsError(pathname);
            }
            if (code && LINK_UNSUPPORTED_CODES.has(code)) {
              try {
                await writeFile(target, body, { flag: "wx" });
              } catch (wxErr) {
                if ((wxErr as NodeJS.ErrnoException)?.code === "EEXIST") {
                  throw new BlobAlreadyExistsError(pathname);
                }
                throw wxErr;
              }
              info = await stat(target);
            } else {
              throw err;
            }
          }
        } else {
          await rename(tmp, target);
        }
      } finally {
        await unlink(tmp).catch(() => {});
      }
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
      let fh;
      try {
        fh = await open(target, "r");
        const [bytes, info] = await Promise.all([fh.readFile(), fh.stat()]);
        return {
          body: new Uint8Array(bytes),
          contentType: "application/octet-stream",
          uploadedAt: info.mtime,
        };
      } catch (err) {
        if ((err as NodeJS.ErrnoException)?.code === "ENOENT") return null;
        throw err;
      } finally {
        await fh?.close().catch(() => {});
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
