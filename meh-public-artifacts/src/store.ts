import { traceCall } from "./telemetry.ts";

export interface StoredBlob {
  path: string;
  uploadedAt: Date;
}

export interface BlobPage {
  blobs: StoredBlob[];
  cursor?: string;
}

export interface BlobStore {
  put(path: string, body: Uint8Array): Promise<void>;
  get(path: string): Promise<Uint8Array | undefined>;
  head(path: string): Promise<StoredBlob | undefined>;
  delete(paths: string[]): Promise<void>;
  list(prefix: string, cursor?: string): Promise<BlobPage>;
}

export function tracedStore(store: BlobStore): BlobStore {
  const trace = <T>(action: string, run: () => Promise<T>): Promise<T> => traceCall(`${action} blob`, "storage", { "meh.action": action }, run);
  return {
    put: (path, body) => trace("put", () => store.put(path, body)),
    get: (path) => trace("get", () => store.get(path)),
    head: (path) => trace("head", () => store.head(path)),
    delete: (paths) => trace("delete", () => store.delete(paths)),
    list: (prefix, cursor) => trace("list", () => store.list(prefix, cursor)),
  };
}
