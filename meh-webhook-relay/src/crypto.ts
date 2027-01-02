import { createHash, randomBytes, timingSafeEqual } from "node:crypto";

const sha256 = (data: string | Uint8Array): Buffer => createHash("sha256").update(data).digest();

export const isEqual = (a: string, b: string): boolean => timingSafeEqual(sha256(a), sha256(b));

export const randomId = (): string => randomBytes(32).toString("base64url");

export const bearerOf = (headers: Headers): string | undefined => /^Bearer ([^\s]+)$/i.exec(headers.get("Authorization") ?? "")?.[1];

export const addressOf = (key: string): string => sha256(Buffer.from(key, "base64url")).toString("base64url");
