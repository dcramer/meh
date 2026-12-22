import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import http2 from "node:http2";
import os from "node:os";
import path from "node:path";
import { after, before, describe, it } from "node:test";
import { ApnsClient } from "./apns.js";
import { createRelay } from "./handler.js";
import { RateLimiter } from "./limits.js";
import { canonicalPushMessage } from "./verify.js";

function makeSelfSignedCert() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "meh-relay-tls-"));
  const keyPath = path.join(dir, "key.pem");
  const certPath = path.join(dir, "cert.pem");
  execFileSync(
    "openssl",
    [
      "req",
      "-x509",
      "-newkey",
      "ec",
      "-pkeyopt",
      "ec_paramgen_curve:prime256v1",
      "-keyout",
      keyPath,
      "-out",
      certPath,
      "-days",
      "1",
      "-nodes",
      "-subj",
      "/CN=localhost",
      "-addext",
      "subjectAltName=DNS:localhost,IP:127.0.0.1",
    ],
    { stdio: "ignore" }
  );
  const key = fs.readFileSync(keyPath, "utf8");
  const cert = fs.readFileSync(certPath, "utf8");
  fs.rmSync(dir, { recursive: true, force: true });
  return { key, cert };
}

function makeGateway() {
  const { publicKey, privateKey } = crypto.generateKeyPairSync("ed25519");
  const spki = publicKey.export({ format: "der", type: "spki" });
  const rawPub = spki.subarray(spki.length - 32).toString("base64url");
  return {
    publicKey: rawPub,
    sign(fields) {
      const msg = Buffer.from(canonicalPushMessage(fields), "utf8");
      return crypto.sign(null, msg, privateKey).toString("base64url");
    },
  };
}

function verifyApnsJwt(authHeader, apnsPublicKey, expectedKeyId, expectedTeamId) {
  assert.ok(authHeader?.startsWith("bearer "));
  const token = authHeader.slice("bearer ".length);
  const [headerB64, claimsB64, sigB64] = token.split(".");
  assert.ok(headerB64 && claimsB64 && sigB64);
  const header = JSON.parse(Buffer.from(headerB64, "base64url").toString("utf8"));
  const claims = JSON.parse(Buffer.from(claimsB64, "base64url").toString("utf8"));
  assert.equal(header.alg, "ES256");
  assert.equal(header.kid, expectedKeyId);
  assert.equal(claims.iss, expectedTeamId);
  assert.equal(typeof claims.iat, "number");
  const valid = crypto.verify(
    "sha256",
    Buffer.from(`${headerB64}.${claimsB64}`, "utf8"),
    { key: apnsPublicKey, dsaEncoding: "ieee-p1363" },
    Buffer.from(sigB64, "base64url")
  );
  assert.equal(valid, true);
}

describe("push relay", () => {
  const secret = "test-pass-secret-at-least-32-bytes-long";
  const keyId = "ABC1234567";
  const teamId = "GYRQ5A56S5";
  const tokenA = "a".repeat(64);
  const tokenB = "b".repeat(64);
  const apnsKeys = crypto.generateKeyPairSync("ec", { namedCurve: "prime256v1" });
  const apnsPem = apnsKeys.privateKey.export({ format: "pem", type: "pkcs8" });

  let tlsCert;
  let mockApns;
  let mockApnsPort;
  let apnsRequests = [];
  let apnsSessions = 0;
  let apnsResponder = () => ({ status: 200, id: "apns-msg-1", body: null });

  let relayServer;
  let relayUrl;
  let apnsClient;
  let clockMs = 1_750_000_000_000;

  before(async () => {
    tlsCert = makeSelfSignedCert();
    mockApns = http2.createSecureServer({ key: tlsCert.key, cert: tlsCert.cert });
    mockApns.on("session", () => {
      apnsSessions += 1;
    });
    mockApns.on("stream", (stream, headers) => {
      const chunks = [];
      stream.on("data", (chunk) => chunks.push(chunk));
      stream.on("end", () => {
        const bodyText = Buffer.concat(chunks).toString("utf8");
        const parsed = bodyText ? JSON.parse(bodyText) : null;
        apnsRequests.push({ headers, body: parsed });
        const reply = apnsResponder({ headers, body: parsed });
        const outHeaders = { ":status": reply.status };
        if (reply.id) {
          outHeaders["apns-id"] = reply.id;
        }
        stream.respond(outHeaders);
        stream.end(reply.body ? JSON.stringify(reply.body) : undefined);
      });
    });
    await new Promise((resolve) => mockApns.listen(0, "127.0.0.1", resolve));
    mockApnsPort = mockApns.address().port;

    apnsClient = new ApnsClient({
      keyId,
      teamId,
      privateKey: apnsPem,
      topic: "tools.meh.phone",
      prodOrigin: `https://127.0.0.1:${mockApnsPort}`,
      sandboxOrigin: `https://127.0.0.1:${mockApnsPort}`,
      ca: tlsCert.cert,
      now: () => clockMs,
    });
    const relay = createRelay({
      passSecret: secret,
      apns: apnsClient,
      limiter: new RateLimiter({ limit: 3, windowMs: 60_000 }),
      passIpLimiter: new RateLimiter({ limit: 2, windowMs: 60_000 }),
      pushIpLimiter: new RateLimiter({ limit: 100, windowMs: 60_000 }),
      gatewayLimiter: new RateLimiter({ limit: 100, windowMs: 60_000 }),
      badTokenLimiter: new RateLimiter({ limit: 2, windowMs: 60_000 }),
      now: () => clockMs,
    });
    relayServer = http.createServer((req, res) => relay.route(req, res));
    await new Promise((resolve) => relayServer.listen(0, "127.0.0.1", resolve));
    relayUrl = `http://127.0.0.1:${relayServer.address().port}`;
  });

  after(async () => {
    apnsClient.close();
    await new Promise((resolve) => relayServer.close(resolve));
    await new Promise((resolve) => mockApns.close(resolve));
  });

  async function post(pathname, body, ip = "198.51.100.1") {
    const response = await fetch(`${relayUrl}${pathname}`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        "x-vercel-forwarded-for": ip,
      },
      body: JSON.stringify(body),
    });
    return { status: response.status, headers: response.headers, json: await response.json() };
  }

  let ipCounter = 1;
  async function issueFor(token, gateway, sandbox = false) {
    ipCounter += 1;
    const res = await post("/v1/pass", { token, gateway: gateway.publicKey, sandbox }, `198.51.100.${ipCounter}`);
    assert.equal(res.status, 200);
    return res.json.pass;
  }

  it("answers health checks with security headers", async () => {
    const res = await fetch(`${relayUrl}/v1/health`);
    assert.equal(res.status, 200);
    assert.equal(res.headers.get("cache-control"), "no-store");
    assert.equal(res.headers.get("x-content-type-options"), "nosniff");
    assert.deepEqual(await res.json(), { ok: true });
  });

  it("delivers an encrypted alert over HTTP/2 with a valid ES256 APNs JWT and reuses the session", async () => {
    apnsRequests = [];
    const gateway = makeGateway();
    const pass = await issueFor(tokenA, gateway);
    const sent = Math.floor(clockMs / 1000);
    const sealed = Buffer.alloc(2097, 7).toString("base64url");
    const fields = { sent, token: tokenA, thread: "t-collapse-1", until: sent + 3600, silent: false, sealed };
    const signature = gateway.sign(fields);

    const res = await post("/v1/push", { ...fields, pass, signature });
    assert.equal(res.status, 200);
    assert.deepEqual(res.json, { ok: true, id: "apns-msg-1" });
    assert.equal(apnsRequests.length, 1);
    const req = apnsRequests[0];
    assert.equal(req.headers[":path"], `/3/device/${tokenA}`);
    assert.equal(req.headers["apns-topic"], "tools.meh.phone");
    assert.equal(req.headers["apns-push-type"], "alert");
    assert.equal(req.headers["apns-priority"], "10");
    assert.equal(req.headers["apns-collapse-id"], "t-collapse-1");
    assert.equal(req.headers["apns-expiration"], String(sent + 3600));
    verifyApnsJwt(req.headers.authorization, apnsKeys.publicKey, keyId, teamId);
    assert.deepEqual(req.body, {
      aps: {
        "mutable-content": 1,
        alert: { body: "A thread needs you" },
        sound: "default",
      },
      sealed,
    });

    const sessionsBefore = apnsSessions;
    const silentFields = { sent, token: tokenA, thread: "t-collapse-1", until: sent + 60, silent: true, sealed: "" };
    const silentRes = await post("/v1/push", { ...silentFields, pass, signature: gateway.sign(silentFields) });
    assert.equal(silentRes.status, 200);
    assert.equal(apnsSessions, sessionsBefore);
    assert.equal(apnsRequests[1].headers["apns-push-type"], "background");
    assert.equal(apnsRequests[1].headers["apns-priority"], "5");
    assert.deepEqual(apnsRequests[1].body, {
      aps: { "content-available": 1, "thread-id": "t-collapse-1" },
      sealed: "",
    });
  });

  it("blocks another gateway, another device token, header injection, and bad timestamps", async () => {
    const gatewayA = makeGateway();
    const gatewayB = makeGateway();
    const pass = await issueFor(tokenB, gatewayA);
    const sent = Math.floor(clockMs / 1000);
    const sealed = Buffer.from("secret").toString("base64url");

    const wrongGateway = { sent, token: tokenB, thread: "t1", until: 0, silent: false, sealed };
    const res1 = await post("/v1/push", { ...wrongGateway, pass, signature: gatewayB.sign(wrongGateway) });
    assert.equal(res1.status, 401);
    assert.equal(res1.json.error, "invalid_signature");

    const wrongToken = { sent, token: tokenA, thread: "t1", until: 0, silent: false, sealed };
    const res2 = await post("/v1/push", { ...wrongToken, pass, signature: gatewayA.sign(wrongToken) });
    assert.equal(res2.status, 403);
    assert.equal(res2.json.error, "token_mismatch");

    const stale = { sent: sent - 600, token: tokenB, thread: "t1", until: 0, silent: false, sealed };
    const res3 = await post("/v1/push", { ...stale, pass, signature: gatewayA.sign(stale) });
    assert.equal(res3.status, 401);
    assert.equal(res3.json.error, "stale_timestamp");

    const injectedThread = { sent, token: tokenB, thread: "t1\n0\n0", until: 0, silent: false, sealed };
    const res4 = await post("/v1/push", { ...injectedThread, pass, signature: gatewayA.sign(injectedThread) });
    assert.equal(res4.status, 400);
    assert.equal(res4.json.error, "invalid_thread");

    const farFuture = { sent, token: tokenB, thread: "t1", until: sent + 60 * 24 * 60 * 60, silent: false, sealed };
    const res5 = await post("/v1/push", { ...farFuture, pass, signature: gatewayA.sign(farFuture) });
    assert.equal(res5.status, 400);
    assert.equal(res5.json.error, "invalid_until");
  });

  it("rate limits /v1/pass per IP", async () => {
    const gateway = makeGateway();
    const ip = "203.0.113.50";
    for (let i = 0; i < 2; i += 1) {
      const res = await post("/v1/pass", { token: tokenA, gateway: gateway.publicKey }, ip);
      assert.equal(res.status, 200);
    }
    const limited = await post("/v1/pass", { token: tokenA, gateway: gateway.publicKey }, ip);
    assert.equal(limited.status, 429);
    assert.equal(limited.json.error, "rate_limited");
  });

  it("forwards 410 unregistered, throttles gateways spamming bad tokens, and sanitizes APNs errors", async () => {
    const gateway = makeGateway();
    const tokenC = "c".repeat(64);
    const pass = await issueFor(tokenC, gateway);
    const sent = Math.floor(clockMs / 1000);

    const tooBig = Buffer.alloc(2851, 1).toString("base64url");
    const bigFields = { sent, token: tokenC, thread: "t1", until: 0, silent: false, sealed: tooBig };
    const bigRes = await post("/v1/push", { ...bigFields, pass, signature: gateway.sign(bigFields) });
    assert.equal(bigRes.status, 413);
    assert.equal(bigRes.json.error, "sealed_too_large");

    const prev = apnsResponder;
    apnsResponder = () => ({ status: 500, body: { reason: "InternalServerError" } });
    try {
      const fields = { sent, token: tokenC, thread: "t1", until: 0, silent: false, sealed: "abc" };
      const res = await post("/v1/push", { ...fields, pass, signature: gateway.sign(fields) });
      assert.equal(res.status, 502);
      assert.equal(res.json.error, "apns_error");
    } finally {
      apnsResponder = prev;
    }

    apnsResponder = () => ({ status: 410, body: { reason: "Unregistered" } });
    try {
      const tokenE = "e".repeat(64);
      const passE = await issueFor(tokenE, gateway);
      const fields = { sent, token: tokenE, thread: "t1", until: 0, silent: false, sealed: "abc" };
      const sig = gateway.sign(fields);
      assert.equal((await post("/v1/push", { ...fields, pass: passE, signature: sig })).status, 410);
      assert.equal((await post("/v1/push", { ...fields, pass: passE, signature: sig })).status, 410);
      const blocked = await post("/v1/push", { ...fields, pass: passE, signature: sig });
      assert.equal(blocked.status, 429);
      assert.equal(blocked.json.error, "bad_token_limit");
    } finally {
      apnsResponder = prev;
    }
  });

  it("rate limits per device token", async () => {
    const gateway = makeGateway();
    const tokenD = "d".repeat(64);
    const pass = await issueFor(tokenD, gateway);
    const sent = Math.floor(clockMs / 1000);
    const fields = { sent, token: tokenD, thread: "t1", until: 0, silent: false, sealed: "abc" };
    const signature = gateway.sign(fields);

    for (let i = 0; i < 3; i += 1) {
      const res = await post("/v1/push", { ...fields, pass, signature });
      assert.equal(res.status, 200);
    }
    const limited = await post("/v1/push", { ...fields, pass, signature });
    assert.equal(limited.status, 429);
    assert.equal(limited.json.error, "rate_limited");
    assert.ok(Number(limited.headers.get("retry-after")) >= 1);
  });
});
