import { createHash, createHmac, randomBytes, timingSafeEqual } from "node:crypto";

const TOKEN_RE = /^[A-Za-z0-9_-]{22,48}$/;
const IDEMPOTENCY_KEY_RE = /^[A-Za-z0-9._:~-]{16,128}$/;
const MANAGE_PREFIX = "v1.";
const IDEMPOTENCY_DOMAIN = "idempotency-v1";

export function generatePublicToken(): string {
  return randomBytes(16).toString("base64url");
}

export function isValidToken(token: string): boolean {
  return TOKEN_RE.test(token);
}

export function isValidIdempotencyKey(key: string): boolean {
  return IDEMPOTENCY_KEY_RE.test(key);
}

export function deriveIdempotentToken(secret: string, idempotencyKey: string): string {
  return createHmac("sha256", secret)
    .update(`${IDEMPOTENCY_DOMAIN}:${idempotencyKey}`)
    .digest()
    .subarray(0, 16)
    .toString("base64url");
}

export function sha256Digest(bytes: Uint8Array): Buffer {
  return createHash("sha256").update(bytes).digest();
}

export function digestsEqual(a: Uint8Array, b: Uint8Array): boolean {
  return a.byteLength === b.byteLength && timingSafeEqual(a, b);
}

export function deriveManageToken(secret: string, token: string): string {
  const mac = createHmac("sha256", secret).update(`manage:v1:${token}`).digest("base64url");
  return `${MANAGE_PREFIX}${mac}`;
}

export function verifySecret(expected: string, provided: string | undefined): boolean {
  if (!expected || !provided) return false;
  const expectedBuf = Buffer.from(expected, "utf8");
  const providedBuf = Buffer.from(provided, "utf8");
  return expectedBuf.length === providedBuf.length && timingSafeEqual(expectedBuf, providedBuf);
}

export function verifyManageToken(
  secrets: readonly string[],
  token: string,
  provided: string | undefined,
): boolean {
  if (!provided || !provided.startsWith(MANAGE_PREFIX)) return false;
  for (const secret of secrets) {
    if (!secret) continue;
    if (verifySecret(deriveManageToken(secret, token), provided)) {
      return true;
    }
  }
  return false;
}

export function bearerToken(header: string | string[] | undefined): string | undefined {
  const value = Array.isArray(header) ? header[0] : header;
  if (!value) return undefined;
  const match = /^Bearer\s+(.+)$/i.exec(value.trim());
  return match?.[1]?.trim();
}
