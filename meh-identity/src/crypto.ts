import { createCipheriv, createDecipheriv, createHash, hkdfSync, randomBytes, timingSafeEqual } from "node:crypto";

const SECRET_BYTES = 32;
const IV_BYTES = 12;
const TAG_BYTES = 16;

export const randomSecret = (): string => randomBytes(SECRET_BYTES).toString("base64url");

export const sha256 = (text: string): Buffer => createHash("sha256").update(text).digest();

export const challengeOf = (verifier: string): string => sha256(verifier).toString("base64url");

export const isEqual = (a: string, b: string): boolean => timingSafeEqual(sha256(a), sha256(b));

export function isBearer(header: string | null, secret: string): boolean {
  const given = /^Bearer ([^\s]+)$/i.exec(header ?? "")?.[1];
  return given !== undefined && isEqual(given, secret);
}

const sealingKey = (secret: string): Buffer => Buffer.from(hkdfSync("sha256", secret, "", "meh-identity sign-in cookie", SECRET_BYTES));

export function seal(value: unknown, secret: string): string {
  const iv = randomBytes(IV_BYTES);
  const cipher = createCipheriv("aes-256-gcm", sealingKey(secret), iv);
  const sealed = Buffer.concat([cipher.update(JSON.stringify(value), "utf8"), cipher.final()]);
  return Buffer.concat([iv, cipher.getAuthTag(), sealed]).toString("base64url");
}

export function unseal(text: string, secret: string): unknown {
  const all = Buffer.from(text, "base64url");
  if (all.length <= IV_BYTES + TAG_BYTES) return undefined;
  try {
    const decipher = createDecipheriv("aes-256-gcm", sealingKey(secret), all.subarray(0, IV_BYTES), { authTagLength: TAG_BYTES });
    decipher.setAuthTag(all.subarray(IV_BYTES, IV_BYTES + TAG_BYTES));
    const opened = Buffer.concat([decipher.update(all.subarray(IV_BYTES + TAG_BYTES)), decipher.final()]);
    return JSON.parse(opened.toString("utf8"));
  } catch {
    return undefined;
  }
}
