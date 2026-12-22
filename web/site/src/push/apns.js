import crypto from "node:crypto";
import http2 from "node:http2";

const PROD_ORIGIN = "https://api.push.apple.com";
const SANDBOX_ORIGIN = "https://api.sandbox.push.apple.com";
const JWT_REFRESH_MS = 50 * 60 * 1000;
const DEFAULT_TIMEOUT_MS = 8000;
const MAX_APNS_PAYLOAD_BYTES = 4096;
const FALLBACK_BODY = "A thread needs you";

export function decodePem(raw) {
  if (typeof raw !== "string" || raw.trim().length === 0) {
    throw new Error("APNS_KEY is missing");
  }
  const trimmed = raw.trim();
  const normalized = trimmed.includes("BEGIN ")
    ? trimmed.replace(/\\n/g, "\n")
    : Buffer.from(trimmed, "base64").toString("utf8");
  return crypto.createPrivateKey(normalized);
}

function base64url(value) {
  return Buffer.from(value).toString("base64url");
}

export class ApnsClient {
  constructor({
    keyId,
    teamId,
    privateKey,
    topic = "tools.meh.phone",
    prodOrigin = PROD_ORIGIN,
    sandboxOrigin = SANDBOX_ORIGIN,
    ca,
    timeoutMs = DEFAULT_TIMEOUT_MS,
    now = () => Date.now(),
  }) {
    this.keyId = keyId;
    this.teamId = teamId;
    this.privateKey = typeof privateKey === "string" ? decodePem(privateKey) : privateKey;
    this.topic = topic;
    this.prodOrigin = prodOrigin;
    this.sandboxOrigin = sandboxOrigin;
    this.ca = ca;
    this.timeoutMs = timeoutMs;
    this.now = now;
    this.cachedJwt = null;
    this.cachedJwtAt = 0;
    this.sessions = new Map();
  }

  jwt() {
    const current = this.now();
    if (this.cachedJwt && current - this.cachedJwtAt < JWT_REFRESH_MS) {
      return this.cachedJwt;
    }
    const header = base64url(JSON.stringify({ alg: "ES256", kid: this.keyId }));
    const claims = base64url(JSON.stringify({ iss: this.teamId, iat: Math.floor(current / 1000) }));
    const input = `${header}.${claims}`;
    const signature = crypto.sign("sha256", Buffer.from(input, "utf8"), {
      key: this.privateKey,
      dsaEncoding: "ieee-p1363",
    });
    this.cachedJwt = `${input}.${base64url(signature)}`;
    this.cachedJwtAt = current;
    return this.cachedJwt;
  }

  sessionFor(origin) {
    const existing = this.sessions.get(origin);
    if (existing && !existing.closed && !existing.destroyed) {
      return existing;
    }
    const options = this.ca ? { ca: this.ca } : {};
    const session = http2.connect(origin, options);
    const drop = () => {
      if (this.sessions.get(origin) === session) {
        this.sessions.delete(origin);
      }
    };
    session.on("close", drop);
    session.on("goaway", drop);
    session.on("error", drop);
    this.sessions.set(origin, session);
    return session;
  }

  async send({ token, sealed, thread, until, silent = false, sandbox = false }) {
    const origin = sandbox ? this.sandboxOrigin : this.prodOrigin;
    const payload = silent
      ? {
          aps: {
            "content-available": 1,
            ...(thread ? { "thread-id": thread } : {}),
          },
          sealed,
        }
      : {
          aps: {
            "mutable-content": 1,
            alert: { body: FALLBACK_BODY },
            sound: "default",
          },
          sealed,
        };
    const body = Buffer.from(JSON.stringify(payload), "utf8");
    if (body.length > MAX_APNS_PAYLOAD_BYTES) {
      return { status: 413, reason: "sealed_too_large" };
    }
    const headers = {
      ":method": "POST",
      ":path": `/3/device/${token}`,
      authorization: `bearer ${this.jwt()}`,
      "apns-topic": this.topic,
      "apns-push-type": silent ? "background" : "alert",
      "apns-priority": silent ? "5" : "10",
      "apns-expiration": String(until),
      "content-type": "application/json",
      "content-length": String(body.length),
    };
    if (thread) {
      headers["apns-collapse-id"] = thread;
    }
    const session = this.sessionFor(origin);
    return new Promise((resolve, reject) => {
      let settled = false;
      const done = (fn, value) => {
        if (settled) {
          return;
        }
        settled = true;
        fn(value);
      };
      const req = session.request(headers);
      let status = 0;
      let apnsId = null;
      const chunks = [];
      req.setTimeout(this.timeoutMs, () => {
        req.close(http2.constants.NGHTTP2_CANCEL);
        done(reject, new Error("apns_timeout"));
      });
      req.on("response", (responseHeaders) => {
        status = Number(responseHeaders[":status"] ?? 0);
        apnsId = responseHeaders["apns-id"] ?? null;
      });
      req.on("data", (chunk) => chunks.push(chunk));
      req.on("error", (error) => done(reject, error));
      req.on("end", () => {
        const raw = Buffer.concat(chunks).toString("utf8");
        let parsed = null;
        if (raw.length > 0) {
          try {
            parsed = JSON.parse(raw);
          } catch {
            parsed = null;
          }
        }
        const reason = parsed?.reason ?? null;
        if (status === 200) {
          done(resolve, { status: 200, ok: true, id: apnsId });
          return;
        }
        if (status === 410 || (status === 400 && (reason === "BadDeviceToken" || reason === "Unregistered"))) {
          done(resolve, { status: 410, reason: "unregistered" });
          return;
        }
        if (status === 429) {
          done(resolve, { status: 429, reason: "too_many_requests" });
          return;
        }
        done(resolve, { status: 502, reason: "apns_error" });
      });
      req.end(body);
    });
  }

  close() {
    for (const session of this.sessions.values()) {
      session.close();
    }
    this.sessions.clear();
  }
}
