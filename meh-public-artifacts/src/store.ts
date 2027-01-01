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
