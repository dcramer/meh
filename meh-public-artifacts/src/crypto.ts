import { createHash, createHmac, randomBytes, timingSafeEqual } from "node:crypto";

const LINK_TOKEN = /^[A-Za-z0-9_-]{22,48}$/;

export const sha256 = (data: string | Uint8Array): Buffer => createHash("sha256").update(data).digest();

export const isEqual = (a: string, b: string): boolean => timingSafeEqual(sha256(a), sha256(b));

export const newLinkToken = (): string => randomBytes(16).toString("base64url");

export const isLinkToken = (text: string): boolean => LINK_TOKEN.test(text);

export const newBlobPath = (): string => `b/${randomBytes(32).toString("base64url")}.bin`;

export const bearerOf = (headers: Headers): string | undefined => /^Bearer ([^\s]+)$/i.exec(headers.get("Authorization") ?? "")?.[1];

const legacyManageToken = (secret: string, linkToken: string): string =>
  `v1.${createHmac("sha256", secret).update(`manage:v1:${linkToken}`).digest("base64url")}`;

export const isLegacyManageToken = (secrets: readonly string[], linkToken: string, given: string): boolean =>
  secrets.some((secret) => isEqual(legacyManageToken(secret, linkToken), given));
