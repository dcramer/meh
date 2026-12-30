import {
  bearerToken,
  deriveManageToken,
  generatePublicToken,
  isValidToken,
  verifyManageToken,
  verifySecret,
} from "./crypto.ts";
import { MAX_COMPRESSED_BYTES, ValidationError, validateGzippedHtml } from "./gzip.ts";
import type { BlobStore } from "./store.ts";

export const TTL_DAYS = 30;
export const TTL_MS = TTL_DAYS * 24 * 60 * 60 * 1000;
export const BLOB_PREFIX = "v1/";
export const BLOB_CACHE_MAX_AGE_SECONDS = 60;
const CLEANUP_BATCH_SIZE = 200;

export interface ServiceConfig {
  publicUrl: string;
  serverSecret: string;
  serverSecretPrev?: string;
  cronSecret?: string;
  closed: boolean;
  now?: () => number;
}

export interface ApiResponse {
  status: number;
  headers?: Record<string, string>;
  body: unknown;
}

export function configFromEnv(env: NodeJS.ProcessEnv): ServiceConfig {
  const publicUrl = (env.PUBLIC_URL ?? "https://mehusercontent.com").trim().replace(/\/+$/, "");
  const serverSecret = (env.SERVER_SECRET ?? "").trim();
  const serverSecretPrev = (env.SERVER_SECRET_PREV ?? "").trim() || undefined;
  const cronSecret = (env.CRON_SECRET ?? "").trim() || undefined;
  const closed = env.CLOSED === "1" || env.CLOSED === "true";
  return { publicUrl, serverSecret, serverSecretPrev, cronSecret, closed };
}

export function blobPathname(token: string): string {
  return `${BLOB_PREFIX}${token}.bin`;
}

export function shareUrl(publicUrl: string, token: string): string {
  return `${publicUrl.replace(/\/+$/, "")}/s/${token}`;
}

export function secretsOf(config: ServiceConfig): string[] {
  return config.serverSecretPrev
    ? [config.serverSecret, config.serverSecretPrev]
    : [config.serverSecret];
}

export async function handlePublish(
  store: BlobStore,
  config: ServiceConfig,
  rawBody: Uint8Array,
  _headers: Record<string, string | string[] | undefined>,
): Promise<ApiResponse> {
  if (config.closed) {
    return { status: 503, body: { error: "Publishing is temporarily closed" } };
  }
  if (!config.serverSecret) {
    return { status: 500, body: { error: "Service misconfigured" } };
  }

  let validated;
  try {
    validated = await validateGzippedHtml(rawBody);
  } catch (err) {
    if (err instanceof ValidationError) {
      return { status: err.status, body: { error: err.message } };
    }
    throw err;
  }

  const token = generatePublicToken();
  const manageToken = deriveManageToken(config.serverSecret, token);
  const stored = await store.put(blobPathname(token), validated.compressed, {
    contentType: "application/octet-stream",
    cacheControlMaxAge: BLOB_CACHE_MAX_AGE_SECONDS,
    allowOverwrite: false,
  });
  const expiresAt = stored.uploadedAt.getTime() + TTL_MS;

  return {
    status: 201,
    headers: { "Cache-Control": "no-store" },
    body: {
      token,
      manage_token: manageToken,
      url: shareUrl(config.publicUrl, token),
      expires_at_ms: expiresAt,
      bytes: validated.compressed.byteLength,
      uncompressed_bytes: validated.uncompressedBytes,
    },
  };
}

export async function handleUpdate(
  store: BlobStore,
  config: ServiceConfig,
  token: string,
  rawBody: Uint8Array,
  headers: Record<string, string | string[] | undefined>,
): Promise<ApiResponse> {
  if (config.closed) {
    return { status: 503, body: { error: "Publishing is temporarily closed" } };
  }
  if (!config.serverSecret) {
    return { status: 500, body: { error: "Service misconfigured" } };
  }
  if (!isValidToken(token)) {
    return { status: 404, body: { error: "Artifact not found" } };
  }
  const provided = bearerToken(headerValue(headers, "authorization"));
  if (!verifyManageToken(secretsOf(config), token, provided)) {
    return { status: 403, body: { error: "Invalid manage token" } };
  }
  const now = config.now ? config.now() : Date.now();

  let validated;
  try {
    validated = await validateGzippedHtml(rawBody);
  } catch (err) {
    if (err instanceof ValidationError) {
      return { status: err.status, body: { error: err.message } };
    }
    throw err;
  }

  const pathname = blobPathname(token);
  const existing = await store.head(pathname);
  if (!existing || existing.uploadedAt.getTime() + TTL_MS <= now) {
    return { status: 404, body: { error: "Published artifact not found or already expired" } };
  }

  const stored = await store.put(pathname, validated.compressed, {
    contentType: "application/octet-stream",
    cacheControlMaxAge: BLOB_CACHE_MAX_AGE_SECONDS,
    allowOverwrite: true,
  });
  const expiresAt = stored.uploadedAt.getTime() + TTL_MS;

  return {
    status: 200,
    headers: { "Cache-Control": "no-store" },
    body: {
      token,
      url: shareUrl(config.publicUrl, token),
      expires_at_ms: expiresAt,
      bytes: validated.compressed.byteLength,
      uncompressed_bytes: validated.uncompressedBytes,
    },
  };
}

export async function handleDelete(
  store: BlobStore,
  config: ServiceConfig,
  token: string,
  headers: Record<string, string | string[] | undefined>,
): Promise<ApiResponse> {
  if (!config.serverSecret) {
    return { status: 500, body: { error: "Service misconfigured" } };
  }
  if (!isValidToken(token)) {
    return { status: 404, body: { error: "Artifact not found" } };
  }
  const provided = bearerToken(headerValue(headers, "authorization"));
  if (!verifyManageToken(secretsOf(config), token, provided)) {
    return { status: 403, body: { error: "Invalid manage token" } };
  }
  const pathname = blobPathname(token);
  const existing = await store.head(pathname);
  if (!existing) {
    return { status: 200, headers: { "Cache-Control": "no-store" }, body: { deleted: false } };
  }
  await store.del([existing.url || pathname]);
  return { status: 200, headers: { "Cache-Control": "no-store" }, body: { deleted: true } };
}

export async function handleCleanup(
  store: BlobStore,
  config: ServiceConfig,
  headers: Record<string, string | string[] | undefined>,
  maxDurationMs = 45_000,
): Promise<ApiResponse> {
  if (!config.cronSecret) {
    return { status: 500, body: { error: "CRON_SECRET is not configured" } };
  }
  const provided = bearerToken(headerValue(headers, "authorization"));
  if (!verifySecret(config.cronSecret, provided)) {
    return { status: 401, body: { error: "Unauthorized" } };
  }

  const now = config.now ? config.now() : Date.now();
  const cutoff = now - TTL_MS;
  const startedAt = Date.now();
  let scanned = 0;
  let deleted = 0;
  let unfinished = false;
  let cursor: string | undefined;

  do {
    if (Date.now() - startedAt > maxDurationMs) {
      unfinished = true;
      break;
    }
    const page = await store.list({ prefix: BLOB_PREFIX, cursor, limit: 1000 });
    scanned += page.blobs.length;
    const expired = page.blobs
      .filter((blob) => blob.uploadedAt.getTime() <= cutoff)
      .map((blob) => blob.url || blob.pathname);
    for (let i = 0; i < expired.length; i += CLEANUP_BATCH_SIZE) {
      const batch = expired.slice(i, i + CLEANUP_BATCH_SIZE);
      await store.del(batch);
      deleted += batch.length;
    }
    cursor = page.hasMore ? page.cursor : undefined;
  } while (cursor);

  return {
    status: 200,
    headers: { "Cache-Control": "no-store" },
    body: { scanned, deleted, unfinished },
  };
}

export async function readBoundedBody(
  stream: AsyncIterable<Buffer | Uint8Array | string>,
  maxBytes = MAX_COMPRESSED_BYTES,
): Promise<Uint8Array> {
  const chunks: Buffer[] = [];
  let total = 0;
  for await (const chunk of stream) {
    const buf = typeof chunk === "string" ? Buffer.from(chunk) : Buffer.from(chunk);
    total += buf.byteLength;
    if (total > maxBytes) {
      throw new ValidationError(`Request body exceeds the ${maxBytes}-byte limit`, 413);
    }
    chunks.push(buf);
  }
  return Buffer.concat(chunks);
}

function headerValue(
  headers: Record<string, string | string[] | undefined>,
  name: string,
): string | undefined {
  const lower = name.toLowerCase();
  for (const [k, v] of Object.entries(headers)) {
    if (k.toLowerCase() === lower) {
      return Array.isArray(v) ? v[0] : v;
    }
  }
  return undefined;
}
