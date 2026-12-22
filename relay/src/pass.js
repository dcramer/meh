import crypto from "node:crypto";

const PASS_VERSION = 1;
const PASS_TTL_S = 90 * 24 * 60 * 60;
const TOKEN_PATTERN = /^[0-9a-fA-F]{64,200}$/;
export const BASE64URL_PATTERN = /^[A-Za-z0-9_-]+$/;

export function normalizeToken(value) {
  if (typeof value !== "string" || !TOKEN_PATTERN.test(value)) {
    return null;
  }
  return value.toLowerCase();
}

export function decodeKeyBytes(value) {
  if (typeof value !== "string" || !BASE64URL_PATTERN.test(value)) {
    return null;
  }
  const bytes = Buffer.from(value, "base64url");
  if (bytes.length !== 32) {
    return null;
  }
  return bytes;
}

function sign(secret, body) {
  return crypto.createHmac("sha256", secret).update(body).digest("base64url");
}

export function issuePass(secret, { token, gateway, sandbox = false, nowMs = Date.now() }) {
  const normalizedToken = normalizeToken(token);
  if (!normalizedToken) {
    return { error: "invalid_token" };
  }
  const keyBytes = decodeKeyBytes(gateway);
  if (!keyBytes) {
    return { error: "invalid_gateway" };
  }
  const exp = Math.floor(nowMs / 1000) + PASS_TTL_S;
  const claims = {
    v: PASS_VERSION,
    t: normalizedToken,
    g: keyBytes.toString("base64url"),
    s: sandbox ? 1 : 0,
    exp,
  };
  const body = Buffer.from(JSON.stringify(claims), "utf8").toString("base64url");
  const mac = sign(secret, body);
  return { pass: `${body}.${mac}`, exp };
}

export function verifyPass(secret, pass, { nowMs = Date.now() } = {}) {
  if (typeof pass !== "string") {
    return { error: "invalid_pass" };
  }
  const dot = pass.indexOf(".");
  if (dot <= 0 || dot !== pass.lastIndexOf(".")) {
    return { error: "invalid_pass" };
  }
  const body = pass.slice(0, dot);
  const mac = pass.slice(dot + 1);
  if (!BASE64URL_PATTERN.test(body) || !BASE64URL_PATTERN.test(mac)) {
    return { error: "invalid_pass" };
  }
  const expected = sign(secret, body);
  const macBuf = Buffer.from(mac, "utf8");
  const expectedBuf = Buffer.from(expected, "utf8");
  if (macBuf.length !== expectedBuf.length || !crypto.timingSafeEqual(macBuf, expectedBuf)) {
    return { error: "invalid_pass" };
  }
  let claims;
  try {
    claims = JSON.parse(Buffer.from(body, "base64url").toString("utf8"));
  } catch {
    return { error: "invalid_pass" };
  }
  if (
    !claims ||
    claims.v !== PASS_VERSION ||
    typeof claims.t !== "string" ||
    typeof claims.g !== "string" ||
    typeof claims.exp !== "number"
  ) {
    return { error: "invalid_pass" };
  }
  if (claims.exp <= Math.floor(nowMs / 1000)) {
    return { error: "expired_pass" };
  }
  return {
    token: claims.t,
    gateway: claims.g,
    sandbox: claims.s === 1,
    exp: claims.exp,
  };
}
