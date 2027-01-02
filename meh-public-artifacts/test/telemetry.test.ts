import { hostname, userInfo } from "node:os";
import { gzipSync } from "node:zlib";
import { flush } from "@sentry/node";
import { exportJWK, generateKeyPair, SignJWT } from "jose";
import { afterAll, beforeEach, expect, it, vi } from "vitest";
import type { Config } from "../src/config.ts";
import type { Database, Query } from "../src/database.ts";
import { parseDsn, type Report, sentryFeedback } from "../src/sentry_feedback.ts";
import { PublishingService, routeOf, UNTRACED_ROUTES } from "../src/service.ts";
import { startTelemetry, traceRequest } from "../src/telemetry.ts";
import { testDatabase } from "./database.ts";
import { fakeSentry } from "./fake_sentry.ts";
import { MemoryStore } from "./memory_store.ts";

const ORIGIN = "https://artifacts.example.com";
const ISSUER = "https://id.example.com";
const DATABASE_ADDRESS = "db-host.example.net";
const IP = "203.0.113.77";
const LEGACY = "legacylegacylegacylega";
const { privateKey, publicKey } = await generateKeyPair("ML-DSA-65", { extractable: true });
const config: Config = {
  publicUrl: ORIGIN,
  allowedGitHubIds: "everyone",
  identity: { url: ISSUER, publicKeys: [{ ...(await exportJWK(publicKey)), alg: "ML-DSA-65", kid: "one" }] },
  adminSecret: "admin-secret-".repeat(3),
  cronSecret: "cron-secret-".repeat(3),
  legacySecrets: ["legacy-secret-".repeat(3)],
  isClosed: false,
};

const sentry = await fakeSentry();
await startTelemetry({ SENTRY_DSN: sentry.dsn, VERCEL_GIT_COMMIT_SHA: "0123abc", VERCEL_ENV: "production" }, UNTRACED_ROUTES);
const database = await testDatabase();
let databaseFails: Error | undefined;
const maybeFailing: Database = {
  query: (async (text: string, values?: unknown[]) => {
    if (databaseFails) throw databaseFails;
    return database.query(text, values);
  }) as Query,
  transaction: async (run) => {
    if (databaseFails) throw databaseFails;
    return database.transaction(run);
  },
};
const store = new MemoryStore(Date.now);
const reported: Report[] = [];
let reportsFail = false;
const sendReport = async (report: Report): Promise<void> => {
  if (reportsFail) throw new Error(`fetch to ${report.link} failed`);
  reported.push(report);
};
const service = await PublishingService.start({ config, database: maybeFailing, store, sendReport });

const secrets = new Set([ORIGIN, ISSUER, DATABASE_ADDRESS, IP, LEGACY, "dana-login", "account-of-dana", "424242424", "request-key-of-dana", "page content", "what was reported", "robin@example.com", "user-agent-of-dana", hostname(), userInfo().username]);
for (const secret of [config.adminSecret, config.cronSecret, ...config.legacySecrets]) secrets.add(secret);

beforeEach(async () => {
  await sentry.reset();
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  databaseFails = undefined;
  store.deleteFails = false;
  reportsFail = false;
});
afterAll(async () => {
  sentry.close();
  await database.close();
});

const at = Math.floor(Date.now() / 1000);
const accessToken = (kid: string): Promise<string> =>
  new SignJWT({ iss: ISSUER, aud: ORIGIN, sub: "account-of-dana", client_id: "meh", login: "dana-login", github_id: 424_242_424, iat: at, exp: at + 3600 })
    .setProtectedHeader({ alg: "ML-DSA-65", typ: "at+jwt", kid })
    .sign(privateKey);
const dana = await accessToken("one");
secrets.add(dana);

const ask = (method: string, path: string, bearer?: string, body?: BodyInit): Promise<Response> => {
  const headers = { "X-Forwarded-For": IP, "User-Agent": "user-agent-of-dana", Cookie: "session=cookie-of-dana", "Idempotency-Key": "request-key-of-dana", ...(bearer ? { Authorization: `Bearer ${bearer}` } : {}) };
  const request = new Request(`${ORIGIN}${path}`, { method, headers, ...(body ? { body } : {}) });
  return traceRequest(request, routeOf(request), () => service.handle(request));
};
const page = (text: string): Uint8Array<ArrayBuffer> => new Uint8Array(gzipSync(`<!doctype html><p>page content ${text}</p>`));
async function publishes(): Promise<string> {
  const answer = await ask("POST", "/api/publish", dana, page(String(Math.random())));
  const { token } = (await answer.json()) as { token: string };
  secrets.add(token);
  for (const path of store.blobs.keys()) secrets.add(path);
  return token;
}

async function sent(): Promise<string> {
  await flush();
  const all = sentry.bodies.join("\n");
  for (const secret of [...secrets, "cookie-of-dana"]) for (const form of [secret, encodeURIComponent(secret)]) expect(all, secret).not.toContain(form);
  return all;
}
const itemsOf = (type: string) => sentry.items(type).flatMap(({ payload }) => payload.items);
const attributeOf = (item: any, name: string) => item.attributes[name]?.value;
const requests = (): string[] => itemsOf("span").filter((span) => span.is_segment).map((span) => span.name);

it("sends requests named by route, with the calls they made, and nothing about the page, its link or its owner", async () => {
  await ask("GET", "/api/me", dana);
  await database.query("DELETE FROM publications");
  const token = await publishes();
  await ask("PUT", `/api/publish/${token}`, dana, page("two"));
  for (const path of store.blobs.keys()) secrets.add(path);
  await ask("GET", `/b/${token}.bin`);
  await ask("HEAD", `/b/${token}.bin?secret=${token}`);
  await ask("POST", "/api/report", undefined, JSON.stringify({ token, message: "what was reported", email: "robin@example.com" }));
  await ask("POST", "/admin/who", config.adminSecret, JSON.stringify({ token }));
  await ask("POST", "/admin/suspend", config.adminSecret, JSON.stringify({ token, reason: "a private reason" }));
  await ask("POST", "/admin/unsuspend", config.adminSecret, JSON.stringify({ token }));
  await ask("DELETE", `/api/publish/${token}`, dana);
  expect(await sent()).not.toContain("private reason");

  expect(reported.at(-1)).toEqual({ link: `${ORIGIN}/s/${token}`, message: "what was reported", email: "robin@example.com" });
  expect(new Set(requests())).toEqual(
    new Set(["GET /api/me", "POST /api/publish", "PUT /api/publish/:token", "GET /b/:token.bin", "HEAD /b/:token.bin", "POST /api/report", "POST /admin/who", "POST /admin/suspend", "POST /admin/unsuspend", "DELETE /api/publish/:token"]),
  );
  const calls = itemsOf("span").filter((span) => !span.is_segment).map((span) => span.name);
  expect(calls).toEqual(expect.arrayContaining(["transaction", "INSERT publications", "SELECT uploads", "put blob", "get blob"]));
  const metrics = itemsOf("trace_metric").map((metric) => [metric.name, attributeOf(metric, "meh.action") ?? attributeOf(metric, "meh.outcome")]);
  expect(metrics).toEqual([["page_published", "create"], ["page_published", "update"], ["report", "sent"]]);
  expect(itemsOf("log").map((log) => [log.body, attributeOf(log, "meh.action")])).toEqual(["who", "suspend", "unsuspend"].map((action) => ["link_moderated", action]));
  expect(sentry.items("event")).toEqual([]);
});

it("doesn't report what it refuses as an error", async () => {
  const unknownKey = await accessToken("key-of-dana");
  secrets.add(unknownKey).add("key-of-dana");
  await ask("POST", "/api/publish", "not-a-token", page("x"));
  await ask("POST", "/api/publish", unknownKey, page("x"));
  await ask("POST", "/api/publish", dana, "not a page content");
  await ask("GET", `/b/${LEGACY}.bin`);
  await ask("GET", `/s/${LEGACY}/more`);
  await ask("GET", "/api/cron/cleanup");
  await sent();
  expect(sentry.items("event")).toEqual([]);
  expect(sentry.items("check_in")).toEqual([]);
  expect(itemsOf("log").map((log) => [log.level, log.body])).toEqual([["warn", "unknown_signing_key"]]);
  expect(requests()).not.toContain("unknown route");
});

it("reports a page that's gone from storage and a store that fails, without the link", async () => {
  await database.query("DELETE FROM publications");
  const token = await publishes();
  store.deleteFails = true;
  await ask("DELETE", `/api/publish/${token}`, dana);
  store.deleteFails = false;
  const other = await publishes();
  store.blobs.clear();
  expect((await ask("GET", `/b/${other}.bin`)).status).toBe(503);
  await sent();
  expect(sentry.items("event").map(({ payload }) => [payload.transaction, payload.tags.operation, payload.exception.values[0].value])).toEqual([
    ["DELETE /api/publish/:token", "blob_deletion_failed", "Message withheld"],
    ["GET /b/:token.bin", "request_failed", "The blob of a live link is missing"],
  ]);
});

it("reports a report that couldn't be sent, without what it says", async () => {
  await database.query("DELETE FROM publications");
  const token = await publishes();
  reportsFail = true;
  expect((await ask("POST", "/api/report", undefined, JSON.stringify({ token, message: "what was reported", email: "robin@example.com" }))).status).toBe(503);
  await sent();
  expect(sentry.items("event")).toMatchObject([{ payload: { tags: { operation: "report_failed" }, exception: { values: [{ value: "Message withheld" }] } } }]);
  expect(itemsOf("trace_metric").map((metric) => attributeOf(metric, "meh.outcome"))).toContain("failed");
});

it("still sends a person's report whole, as user feedback", async () => {
  const bodies: string[] = [];
  const send = sentryFeedback(parseDsn("https://key@sentry.example.com/2"), Date.now, async (_, init) => (bodies.push(String(init?.body)), new Response()));
  await send({ link: `${ORIGIN}/s/${LEGACY}`, message: "what was reported", email: "robin@example.com" });
  expect(JSON.parse(bodies[0]!.split("\n")[2]!).contexts.feedback).toEqual({ url: `${ORIGIN}/s/${LEGACY}`, message: "what was reported", contact_email: "robin@example.com" });
  await sent();
});

it("checks in around the cleanup, also when it fails", async () => {
  expect((await ask("GET", "/api/cron/cleanup", config.cronSecret)).status).toBe(200);
  databaseFails = new Error(`connect to ${DATABASE_ADDRESS}`);
  expect((await ask("GET", "/api/cron/cleanup", config.cronSecret)).status).toBe(503);
  await sent();
  const checkIns = sentry.items("check_in").map(({ payload }) => payload);
  const started = checkIns.filter(({ status }) => status === "in_progress").map(({ check_in_id }) => check_in_id);
  expect(new Set(started).size).toBe(2);
  expect(new Set(checkIns.filter(({ check_in_id }) => started.includes(check_in_id)).map(({ status }) => status))).toEqual(new Set(["in_progress", "ok", "error"]));
  for (const checkIn of checkIns) expect(checkIn).toMatchObject({ monitor_slug: "public-artifacts-cleanup", monitor_config: { checkin_margin: 60 } });
  expect(itemsOf("log").map((log) => [log.body, typeof attributeOf(log, "meh.deleted")])).toEqual([["cleanup_finished", "number"]]);
});

it("says if the database answers, and nothing else", async () => {
  expect(await (await ask("GET", "/api/health")).json()).toEqual({ ok: true });
  databaseFails = Object.assign(new Error(DATABASE_ADDRESS), { code: "ECONNREFUSED", address: DATABASE_ADDRESS });
  const down = await ask("GET", "/api/health");
  expect(down.status).toBe(503);
  expect(await down.text()).not.toContain(DATABASE_ADDRESS);
  await sent();
  expect(itemsOf("span")).toEqual([]);
  expect(sentry.items("event")).toMatchObject([{ payload: { fingerprint: ["db", "ECONNREFUSED"], exception: { values: [{ value: "ECONNREFUSED" }] } } }]);
});

it.each(["hangs", "refuses"] as const)("answers as fast when Sentry %s", async (behavior) => {
  sentry.behavior = behavior;
  databaseFails = new Error("down");
  const from = performance.now();
  for (let request = 0; request < 100; request++) expect((await ask("GET", "/api/health")).status).toBe(503);
  expect(performance.now() - from).toBeLessThan(4_000);
});
