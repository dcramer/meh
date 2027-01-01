import { LINK_MS } from "./publications.ts";
import type { BlobStore } from "./store.ts";

const PREFIX = "v1/";

const pathOf = (token: string): string => `${PREFIX}${token}.bin`;

export class LegacyLinks {
  readonly #store: BlobStore;
  readonly #now: () => number;

  constructor(store: BlobStore, now: () => number) {
    this.#store = store;
    this.#now = now;
  }

  async isLive(token: string): Promise<boolean> {
    const found = await this.#store.head(pathOf(token));
    return found !== undefined && !this.#isExpired(found.uploadedAt);
  }

  async read(token: string): Promise<Uint8Array | undefined> {
    return (await this.isLive(token)) ? this.#store.get(pathOf(token)) : undefined;
  }

  async delete(token: string): Promise<boolean> {
    if (!(await this.#store.head(pathOf(token)))) return false;
    await this.#store.delete([pathOf(token)]);
    return true;
  }

  async deleteExpired(): Promise<number> {
    let deleted = 0;
    let cursor: string | undefined;
    do {
      const page = await this.#store.list(PREFIX, cursor);
      const expired = page.blobs.filter((blob) => this.#isExpired(blob.uploadedAt)).map((blob) => blob.path);
      await this.#store.delete(expired);
      deleted += expired.length;
      cursor = page.cursor;
    } while (cursor);
    return deleted;
  }

  #isExpired(uploadedAt: Date): boolean {
    return uploadedAt.getTime() + LINK_MS <= this.#now();
  }
}
