export interface StoredBlob {
  pathname: string;
  url: string;
  size: number;
  uploadedAt: Date;
}

export interface StoredBlobBody {
  body: Uint8Array;
  contentType: string;
  uploadedAt: Date;
}

export interface ListPage {
  blobs: StoredBlob[];
  cursor?: string;
  hasMore: boolean;
}

export interface PutOptions {
  contentType: string;
  cacheControlMaxAge: number;
  allowOverwrite: boolean;
}

export class BlobAlreadyExistsError extends Error {
  readonly pathname: string;

  constructor(pathname: string) {
    super(`Blob already exists: ${pathname}`);
    this.name = "BlobAlreadyExistsError";
    this.pathname = pathname;
  }
}

export interface BlobStore {
  put(pathname: string, body: Uint8Array, options: PutOptions): Promise<StoredBlob>;
  head(pathname: string): Promise<StoredBlob | null>;
  get(pathname: string, known?: StoredBlob): Promise<StoredBlobBody | null>;
  del(pathnamesOrUrls: string[]): Promise<void>;
  list(options: { prefix: string; cursor?: string; limit?: number }): Promise<ListPage>;
}
