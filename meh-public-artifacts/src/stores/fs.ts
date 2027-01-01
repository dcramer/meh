import { randomUUID } from "node:crypto";
import { mkdir, readdir, readFile, rename, rm, stat, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import type { BlobStore } from "../store.ts";

const PATH = /^(?:[A-Za-z0-9_-]+\/)+[A-Za-z0-9_-]+\.bin$/;
const FINISHED = ".bin";
const UNFINISHED = ".part";

async function unlessMissing<T>(run: Promise<T>): Promise<T | undefined> {
  try {
    return await run;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
    throw error;
  }
}

export function fsBlobStore(folder: string): BlobStore {
  const fileOf = (path: string): string => {
    if (!PATH.test(path)) throw new Error(`Invalid blob path: ${path}`);
    return join(folder, path);
  };
  return {
    async put(path, body) {
      const file = fileOf(path);
      const unfinished = `${file}.${randomUUID()}${UNFINISHED}`;
      await mkdir(dirname(file), { recursive: true });
      try {
        await writeFile(unfinished, body);
        await rename(unfinished, file);
      } finally {
        await rm(unfinished, { force: true });
      }
    },
    async get(path) {
      const body = await unlessMissing(readFile(fileOf(path)));
      return body && new Uint8Array(body);
    },
    async head(path) {
      const found = await unlessMissing(stat(fileOf(path)));
      return found && { path, uploadedAt: found.mtime };
    },
    async delete(paths) {
      for (const path of paths) await rm(fileOf(path), { force: true });
    },
    async list(prefix) {
      const names = (await unlessMissing(readdir(join(folder, prefix)))) ?? [];
      const found = await Promise.all(names.filter((name) => name.endsWith(FINISHED)).map((name) => this.head(`${prefix}${name}`)));
      return { blobs: found.filter((blob) => blob !== undefined) };
    },
  };
}
