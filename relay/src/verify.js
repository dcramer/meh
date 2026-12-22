import crypto from "node:crypto";
import { BASE64URL_PATTERN, decodeKeyBytes } from "./pass.js";

const ED25519_SPKI_PREFIX = Buffer.from("302a300506032b6570032100", "hex");
const MAX_CLOCK_SKEW_S = 300;

export function canonicalPushMessage({ sent, token, thread, until, silent, sealed }) {
  return [
    "meh-push-v1",
    String(sent),
    token,
    thread,
    String(until),
    silent ? "1" : "0",
    sealed,
  ].join("\n");
}

export function verifyGatewaySignature(gatewayB64u, fields, signatureB64u, { nowMs = Date.now() } = {}) {
  if (!Number.isInteger(fields.sent)) {
    return { ok: false, error: "invalid_timestamp" };
  }
  const nowSec = Math.floor(nowMs / 1000);
  if (Math.abs(nowSec - fields.sent) > MAX_CLOCK_SKEW_S) {
    return { ok: false, error: "stale_timestamp" };
  }
  if (typeof signatureB64u !== "string" || !BASE64URL_PATTERN.test(signatureB64u)) {
    return { ok: false, error: "invalid_signature" };
  }
  const keyBytes = decodeKeyBytes(gatewayB64u);
  if (!keyBytes) {
    return { ok: false, error: "invalid_gateway" };
  }
  const sigBytes = Buffer.from(signatureB64u, "base64url");
  if (sigBytes.length !== 64) {
    return { ok: false, error: "invalid_signature" };
  }
  const publicKey = crypto.createPublicKey({
    key: Buffer.concat([ED25519_SPKI_PREFIX, keyBytes]),
    format: "der",
    type: "spki",
  });
  const message = Buffer.from(canonicalPushMessage(fields), "utf8");
  const valid = crypto.verify(null, message, publicKey, sigBytes);
  return valid ? { ok: true } : { ok: false, error: "invalid_signature" };
}
