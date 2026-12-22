import { RateLimiter } from "./limits.js";
import { BASE64URL_PATTERN, issuePass, normalizeToken, verifyPass } from "./pass.js";
import { verifyGatewaySignature } from "./verify.js";

const MAX_BODY_BYTES = 8192;
const MAX_SEALED_BYTES = 2850;
const MAX_UNTIL_HORIZON_S = 30 * 24 * 60 * 60;
const THREAD_PATTERN = /^[A-Za-z0-9._-]{0,64}$/;

function reply(res, status, payload, extraHeaders = {}) {
  const body = JSON.stringify(payload);
  res.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "cache-control": "no-store",
    "x-content-type-options": "nosniff",
    ...extraHeaders,
  });
  res.end(body);
}

function clientIp(req) {
  const vercel = req.headers?.["x-vercel-forwarded-for"];
  if (typeof vercel === "string" && vercel.trim().length > 0) {
    return vercel.split(",")[0].trim();
  }
  const forwarded = req.headers?.["x-forwarded-for"];
  if (typeof forwarded === "string" && forwarded.trim().length > 0) {
    return forwarded.split(",")[0].trim();
  }
  return req.socket?.remoteAddress || "unknown";
}

async function readJson(req) {
  if (req.body && typeof req.body === "object" && !Buffer.isBuffer(req.body)) {
    return { ok: true, data: req.body };
  }
  if (typeof req.body === "string") {
    if (Buffer.byteLength(req.body, "utf8") > MAX_BODY_BYTES) {
      return { ok: false, status: 413, error: "body_too_large" };
    }
    try {
      return { ok: true, data: JSON.parse(req.body) };
    } catch {
      return { ok: false, status: 400, error: "invalid_json" };
    }
  }
  const chunks = [];
  let total = 0;
  for await (const chunk of req) {
    const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
    total += buf.length;
    if (total > MAX_BODY_BYTES) {
      return { ok: false, status: 413, error: "body_too_large" };
    }
    chunks.push(buf);
  }
  if (total === 0) {
    return { ok: false, status: 400, error: "empty_body" };
  }
  try {
    return { ok: true, data: JSON.parse(Buffer.concat(chunks).toString("utf8")) };
  } catch {
    return { ok: false, status: 400, error: "invalid_json" };
  }
}

function validateSealed(value, silent) {
  if (silent && (value === "" || value === undefined)) {
    return { ok: true, value: "" };
  }
  if (typeof value !== "string" || value.length === 0 || !BASE64URL_PATTERN.test(value)) {
    return { ok: false, status: 400, error: "invalid_sealed" };
  }
  if (Buffer.from(value, "base64url").length > MAX_SEALED_BYTES) {
    return { ok: false, status: 413, error: "sealed_too_large" };
  }
  return { ok: true, value };
}

function validateThread(value) {
  if (value === undefined || value === null || value === "") {
    return { ok: true, value: "" };
  }
  if (typeof value !== "string" || !THREAD_PATTERN.test(value)) {
    return { ok: false, status: 400, error: "invalid_thread" };
  }
  return { ok: true, value };
}

function validateUntil(value, nowSec) {
  const until = value ?? 0;
  if (!Number.isInteger(until) || until < 0) {
    return { ok: false, status: 400, error: "invalid_until" };
  }
  if (until !== 0 && (until < nowSec - 60 || until > nowSec + MAX_UNTIL_HORIZON_S)) {
    return { ok: false, status: 400, error: "invalid_until" };
  }
  return { ok: true, value: until };
}

export function createRelay({
  passSecret,
  apns,
  allowSandbox = true,
  limiter = new RateLimiter({ limit: 60 }),
  passIpLimiter = new RateLimiter({ limit: 20 }),
  pushIpLimiter = new RateLimiter({ limit: 600 }),
  gatewayLimiter = new RateLimiter({ limit: 300 }),
  badTokenLimiter = new RateLimiter({ limit: 10 }),
  now = () => Date.now(),
}) {
  if (typeof passSecret !== "string" || passSecret.length < 16) {
    throw new Error("PASS_SECRET must be at least 16 characters");
  }

  async function health(req, res) {
    if (req.method !== "GET" && req.method !== "HEAD") {
      return reply(res, 405, { error: "method_not_allowed" });
    }
    return reply(res, 200, { ok: true });
  }

  async function pass(req, res) {
    if (req.method !== "POST") {
      return reply(res, 405, { error: "method_not_allowed" });
    }
    const nowMs = now();
    const ipRate = passIpLimiter.take(clientIp(req), nowMs);
    if (!ipRate.allowed) {
      return reply(
        res,
        429,
        { error: "rate_limited", retry_after: ipRate.retryAfter },
        { "retry-after": String(ipRate.retryAfter) }
      );
    }
    const parsed = await readJson(req);
    if (!parsed.ok) {
      return reply(res, parsed.status, { error: parsed.error });
    }
    const { token, gateway, sandbox = false } = parsed.data ?? {};
    if (typeof sandbox !== "boolean") {
      return reply(res, 400, { error: "invalid_sandbox" });
    }
    if (sandbox && !allowSandbox) {
      return reply(res, 403, { error: "sandbox_disabled" });
    }
    const issued = issuePass(passSecret, { token, gateway, sandbox, nowMs });
    if (issued.error) {
      return reply(res, 400, { error: issued.error });
    }
    return reply(res, 200, issued);
  }

  async function push(req, res) {
    if (req.method !== "POST") {
      return reply(res, 405, { error: "method_not_allowed" });
    }
    const nowMs = now();
    const ipRate = pushIpLimiter.take(clientIp(req), nowMs);
    if (!ipRate.allowed) {
      return reply(
        res,
        429,
        { error: "rate_limited", retry_after: ipRate.retryAfter },
        { "retry-after": String(ipRate.retryAfter) }
      );
    }
    const parsed = await readJson(req);
    if (!parsed.ok) {
      return reply(res, parsed.status, { error: parsed.error });
    }
    const body = parsed.data ?? {};
    const token = normalizeToken(body.token);
    if (!token) {
      return reply(res, 400, { error: "invalid_token" });
    }
    const silent = Boolean(body.silent);
    const sealedCheck = validateSealed(body.sealed, silent);
    if (!sealedCheck.ok) {
      return reply(res, sealedCheck.status, { error: sealedCheck.error });
    }
    const threadCheck = validateThread(body.thread);
    if (!threadCheck.ok) {
      return reply(res, threadCheck.status, { error: threadCheck.error });
    }
    const untilCheck = validateUntil(body.until, Math.floor(nowMs / 1000));
    if (!untilCheck.ok) {
      return reply(res, untilCheck.status, { error: untilCheck.error });
    }
    const passCheck = verifyPass(passSecret, body.pass, { nowMs });
    if (passCheck.error) {
      return reply(res, 401, { error: passCheck.error });
    }
    if (passCheck.token !== token) {
      return reply(res, 403, { error: "token_mismatch" });
    }
    if (passCheck.sandbox && !allowSandbox) {
      return reply(res, 403, { error: "sandbox_disabled" });
    }
    const sigCheck = verifyGatewaySignature(
      passCheck.gateway,
      {
        sent: body.sent,
        token,
        thread: threadCheck.value,
        until: untilCheck.value,
        silent,
        sealed: sealedCheck.value,
      },
      body.signature,
      { nowMs }
    );
    if (!sigCheck.ok) {
      return reply(res, 401, { error: sigCheck.error });
    }
    const strikes = badTokenLimiter.peek(passCheck.gateway, nowMs);
    if (!strikes.allowed) {
      return reply(
        res,
        429,
        { error: "bad_token_limit", retry_after: strikes.retryAfter },
        { "retry-after": String(strikes.retryAfter) }
      );
    }
    const gwRate = gatewayLimiter.take(passCheck.gateway, nowMs);
    if (!gwRate.allowed) {
      return reply(
        res,
        429,
        { error: "rate_limited", retry_after: gwRate.retryAfter },
        { "retry-after": String(gwRate.retryAfter) }
      );
    }
    const rate = limiter.take(token, nowMs);
    if (!rate.allowed) {
      return reply(
        res,
        429,
        { error: "rate_limited", retry_after: rate.retryAfter },
        { "retry-after": String(rate.retryAfter) }
      );
    }
    try {
      const outcome = await apns.send({
        token,
        sealed: sealedCheck.value,
        thread: threadCheck.value,
        until: untilCheck.value,
        silent,
        sandbox: passCheck.sandbox,
      });
      if (outcome.ok) {
        return reply(res, 200, { ok: true, id: outcome.id });
      }
      if (outcome.status === 410) {
        badTokenLimiter.take(passCheck.gateway, nowMs);
      }
      return reply(res, outcome.status, { error: outcome.reason });
    } catch {
      return reply(res, 502, { error: "apns_unreachable" });
    }
  }

  async function route(req, res) {
    const pathname = new URL(req.url || "/", "http://localhost").pathname;
    if (pathname === "/v1/health" || pathname === "/api/push/v1/health" || pathname === "/") {
      return health(req, res);
    }
    if (pathname === "/v1/pass" || pathname === "/api/push/v1/pass") {
      return pass(req, res);
    }
    if (pathname === "/v1/push" || pathname === "/api/push/v1/push") {
      return push(req, res);
    }
    return reply(res, 404, { error: "not_found" });
  }

  return { health, pass, push, route };
}
