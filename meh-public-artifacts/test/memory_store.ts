import type { BlobStore } from "../src/store.ts";

export class MemoryStore implements BlobStore {
  readonly blobs = new Map<string, { body: Uint8Array; uploadedAt: Date }>();
  beforePut: () => Promise<void> = async () => {};
  deleteFails = false;
  readonly #now: () => number;

  constructor(now: () => number) {
    this.#now = now;
  }

  async put(path: string, body: Uint8Array): Promise<void> {
    await this.beforePut();
    if (this.blobs.has(path)) throw new Error(`${path} exists`);
    this.blobs.set(path, { body, uploadedAt: new Date(this.#now()) });
  }

  async get(path: string): Promise<Uint8Array | undefined> {
    return this.blobs.get(path)?.body;
  }

  async head(path: string) {
    const found = this.blobs.get(path);
    return found && { path, uploadedAt: found.uploadedAt };
  }

  async delete(paths: string[]): Promise<void> {
    if (this.deleteFails) throw new Error("The blob store is down");
    for (const path of paths) this.blobs.delete(path);
  }

  async list(prefix: string, cursor?: string) {
    const all = [...this.blobs].filter(([path]) => path.startsWith(prefix)).map(([path, { uploadedAt }]) => ({ path, uploadedAt }));
    const from = Number(cursor ?? 0);
    const blobs = all.slice(from, from + 2);
    return { blobs, ...(from + 2 < all.length ? { cursor: String(from + 2) } : {}) };
  }
}
