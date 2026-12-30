export interface StoredBlob {
  pathname: string;
  url: string;
  size: number;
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

export interface BlobStore {
  put(pathname: string, body: Uint8Array, options: PutOptions): Promise<StoredBlob>;
  head(pathname: string): Promise<StoredBlob | null>;
  get?(pathname: string): Promise<{ body: Uint8Array; contentType: string; uploadedAt: Date } | null>;
  del(pathnamesOrUrls: string[]): Promise<void>;
  list(options: { prefix: string; cursor?: string; limit?: number }): Promise<ListPage>;
}
