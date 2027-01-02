import { createHash } from "node:crypto";
import { hostname, userInfo } from "node:os";
import * as sdk from "@sentry/node";
import { exportJWK, generateKeyPair } from "jose";
import { afterAll, beforeEach, expect, it, vi } from "vitest";
import type { Config } from "../src/config.ts";
import type { Database, Query } from "../src/database.ts";
import { IdentityService, routeOf, UNTRACED_ROUTES } from "../src/service.ts";
import { startTelemetry, traceRequest } from "../src/telemetry.ts";
import { testDatabase } from "./database.ts";
import { fakeSentry } from "./fake_sentry.ts";

const ID = "https://id.example.com";
const RESOURCE = "https://artifacts.example.com";
const REDIRECT = "http://127.0.0.1:5000/auth/callback";
const VERIFIER = "pkceverifier".repeat(4);
const challenge = createHash("sha256").update(VERIFIER).digest("base64url");
const DATABASE_ADDRESS = "db-host.example.net";
const IP = "203.0.113.77";

const key = JSON.stringify({ ...(await exportJWK((await generateKeyPair("ML-DSA-65", { extractable: true })).privateKey)), alg: "ML-DSA-65", kid: "key-id" });
const config: Config = {
  publicUrl: ID,
  serverSecret: "server-secret-".repeat(3),
  signingKey: key,
  githubClientId: "github-client-id",
  githubClientSecret: "github-client-secret",
  adminSecret: "admin-secret-".repeat(3),
  cronSecret: "cron-secret-".repeat(3),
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
let gitHubAnswer: () => Response;
const fetcher = (async (url: string) =>
  url.endsWith("/access_token") ? gitHubAnswer() : Response.json({ id: 424_242_424, login: "dana-login", created_at: "2015-01-01T00:00:00Z" })) as unknown as typeof fetch;
const service = await IdentityService.start({ config, database: maybeFailing, fetcher });

const secrets = new Set([VERIFIER, challenge, key, JSON.parse(key).priv, DATABASE_ADDRESS, IP, REDIRECT, RESOURCE, "127.0.0.1:5000", "dana-login", "424242424", "gateway-state", "github-code", "gho_token", "user-agent-of-dana", hostname(), userInfo().username]);
for (const secret of [config.serverSecret, config.githubClientId, config.githubClientSecret, config.adminSecret, config.cronSecret]) secrets.add(secret);

beforeEach(async () => {
  await sentry.reset();
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  databaseFails = undefined;
  gitHubAnswer = () => Response.json({ access_token: "gho_token" });
});
afterAll(async () => {
  sentry.close();
  await database.close();
});

const ask = (path: string, init: RequestInit = {}): Promise<Response> => {
  const headers = { "X-Forwarded-For": IP, "User-Agent": "user-agent-of-dana", "sentry-trace": `${"a".repeat(32)}-${"b".repeat(16)}-1`, baggage: "sentry-transaction=from-outside", ...init.headers };
  const request = new Request(`${ID}${path}`, { ...init, headers });
  return traceRequest(request, routeOf(request), () => service.handle(request));
};
const post = (path: string, fields: Record<string, string>): Promise<Response> => ask(path, { method: "POST", body: new URLSearchParams(fields) });
const bearer = (secret: string) => ({ Authorization: `Bearer ${secret}` });

async function comesBack(): Promise<Response> {
  const asked = { response_type: "code", client_id: "meh", redirect_uri: REDIRECT, state: "gateway-state", code_challenge: challenge, code_challenge_method: "S256", resource: RESOURCE };
  const page = await ask(`/authorize?${new URLSearchParams(asked)}`);
  const cookie = page.headers.get("Set-Cookie")!.split(";")[0]!;
  const link = new URL(/<a [^>]*href="([^"]+)"/.exec(await page.text())![1]!.replaceAll("&amp;", "&"));
  const state = link.searchParams.get("state")!;
  for (const secret of [cookie.split("=")[1]!, state, link.searchParams.get("code_challenge")!]) secrets.add(secret);
  return ask(`/callback?${new URLSearchParams({ code: "github-code", state })}`, { headers: { Cookie: cookie } });
}

async function signsIn(): Promise<{ refresh_token: string; user: { id: string } }> {
  const code = new URL((await comesBack()).headers.get("Location")!).searchParams.get("code")!;
  const answer = await post("/token", { grant_type: "authorization_code", client_id: "meh", code, code_verifier: VERIFIER, redirect_uri: REDIRECT, resource: RESOURCE });
  const tokens = (await answer.json()) as { access_token: string; refresh_token: string; user: { id: string } };
  for (const secret of [code, tokens.access_token, tokens.refresh_token, ...tokens.refresh_token.split("."), tokens.user.id]) secrets.add(secret);
  return tokens;
}

async function sent(): Promise<string> {
  await sdk.flush();
  const all = sentry.bodies.join("\n");
  for (const secret of secrets) for (const form of [secret, encodeURIComponent(secret)]) expect(all, secret).not.toContain(form);
  expect(all).not.toMatch(/from-outside|a{32}/);
  return all;
}
const itemsOf = (type: string) => sentry.items(type).flatMap(({ payload }) => payload.items);
const attributeOf = (item: any, name: string) => item.attributes[name]?.value;

it("sends a sign-in as requests named by route, with the calls they made, and nothing about the person", async () => {
  const { refresh_token, user } = await signsIn();
  await post("/token", { grant_type: "refresh_token", client_id: "meh", refresh_token, resource: RESOURCE });
  await post("/revoke", { token: refresh_token });
  await ask("/admin/block", { method: "POST", headers: bearer(config.adminSecret), body: JSON.stringify({ account: user.id, reason: "a private reason" }) });
  await comesBack();
  await ask("/admin/unblock", { method: "POST", headers: bearer(config.adminSecret), body: JSON.stringify({ account: user.id }) });
  expect(await sent()).not.toContain("private reason");

  const spans = itemsOf("span");
  const requests = spans.filter((span) => span.is_segment);
  expect(requests.map((span) => span.name)).toEqual(
    expect.arrayContaining(["GET /authorize", "GET /callback", "POST /token", "POST /revoke", "POST /admin/block", "POST /admin/unblock"]),
  );
  expect(new Set(requests.map((span) => span.trace_id)).size).toBe(requests.length);
  const names = spans.filter((span) => !span.is_segment).map((span) => span.name);
  expect(names).toEqual(expect.arrayContaining(["POST https://github.com/login/oauth/access_token", "GET https://api.github.com/user", "transaction", "INSERT accounts", "INSERT codes", "SELECT grants"]));
  expect(itemsOf("trace_metric").map((metric) => [metric.name, attributeOf(metric, "meh.outcome")])).toEqual([["sign_in", "finished"], ["sign_in", "blocked"]]);
  expect(itemsOf("log").map((log) => [log.body, attributeOf(log, "meh.action")])).toEqual([["account_moderated", "block"], ["account_moderated", "unblock"]]);
  expect(sentry.items("event")).toEqual([]);
});

it("doesn't report what it refuses as an error", async () => {
  for (const path of ["/callback?code=c&state=s", "/authorize?x=1", "/nothing/gho_token", "/cron/cleanup"]) await ask(path);
  await post("/token", { grant_type: "refresh_token", client_id: "meh", refresh_token: "a.b", resource: RESOURCE });
  for (const error of ["bad_verification_code", "unverified_user_email"]) {
    gitHubAnswer = () => Response.json({ error, error_description: "github-code" });
    await comesBack();
  }
  const interrupted = new ReadableStream({ pull: (stream) => stream.error(Object.assign(new Error("aborted"), { code: "ECONNRESET" })) });
  expect((await ask("/token", { method: "POST", body: interrupted, duplex: "half" } as RequestInit)).status).toBe(503);
  await sent();
  expect(sentry.items("event")).toEqual([]);
  expect(sentry.items("check_in")).toEqual([]);
  expect(itemsOf("span").filter((span) => span.is_segment).map((span) => span.name)).not.toContain("unknown route");
});

it("reports that the database is down once, by its code, without its address", async () => {
  databaseFails = Object.assign(new Error(`getaddrinfo ENOTFOUND ${DATABASE_ADDRESS}`), { code: "ENOTFOUND", hostname: DATABASE_ADDRESS });
  expect((await comesBack()).status).toBe(503);
  await sent();
  expect(sentry.items("event")).toHaveLength(1);
  expect(sentry.items("event")[0]!.payload).toMatchObject({
    release: "0123abc",
    environment: "production",
    transaction: "GET /callback",
    tags: { operation: "request_failed", dependency: "db" },
    fingerprint: ["db", "ENOTFOUND"],
    exception: { values: [{ type: "Error", value: "ENOTFOUND" }] },
  });
});

it("withholds an unexpected error's message, its details and its cause's", async () => {
  databaseFails = Object.assign(new Error('duplicate key "dana-login"', { cause: new Error(`postgres://user:pass@${DATABASE_ADDRESS}/main`) }), { code: "23505", detail: "Key (login)=(dana-login) already exists.", parameters: ["dana-login"] });
  await comesBack();
  const all = await sent();
  expect(all).not.toMatch(/duplicate|postgres:|already exists/);
  expect(sentry.items("event")[0]!.payload).toMatchObject({ exception: { values: [{ value: "23505" }] } });
  const { frames } = sentry.items("event")[0]!.payload.exception.values[0].stacktrace;
  for (const { filename } of frames) expect(filename).toMatch(/^(?:node:|node_modules\/|test\/|unknown$)/);
  expect(Object.keys(frames[0]).sort()).toEqual(["colno", "filename", "function", "in_app", "lineno"]);
});

it("withholds every line of a message, also one that looks like a stack", async () => {
  const fake = "    at put-in-by-mistake (/x/node_modules/put-in-by-mistake:1:2)";
  for (const message of [`failed for\n${fake}\n    at node:put-in-by-mistake`, fake]) {
    databaseFails = new Error(message);
    await comesBack();
  }
  databaseFails = new Error(fake);
  expect(databaseFails.stack).toContain(fake);
  databaseFails.message = "changed since";
  await comesBack();
  expect(await sent()).not.toContain("put-in-by-mistake");
  expect(sentry.items("event").map(({ payload }) => payload.exception.values[0].stacktrace.frames.length > 0)).toEqual([true, true, false]);
});

it("sends an error's name only if it can be a class", async () => {
  databaseFails = Object.assign(new Error("failed"), { name: "put in by mistake\n    at put-in-by-mistake (/x:1:2)" });
  await comesBack();
  expect(await sent()).not.toMatch(/put.in.by.mistake/);
  expect(sentry.items("event")[0]?.payload.exception.values[0].type).toBe("Error");
});

it("reports that GitHub can't be reached as one issue, by its code", async () => {
  gitHubAnswer = () => {
    throw new TypeError("fetch failed", { cause: Object.assign(new Error("gho_token"), { code: "ECONNREFUSED" }) });
  };
  await comesBack();
  await sent();
  expect(sentry.items("event")).toMatchObject([
    { payload: { tags: { dependency: "http.client" }, fingerprint: ["http.client", "ECONNREFUSED"], exception: { values: [{ value: "couldn't reach github.com < fetch failed < ECONNREFUSED" }] } } },
  ]);
});

it.each<[string, () => Response, string]>([
  ["is down", () => new Response("github-code", { status: 502 }), "github.com answered 502"],
  ["refuses our secret", () => Response.json({ error: "incorrect_client_credentials" }), "GitHub refused the code: incorrect_client_credentials"],
  ["says something new", () => Response.json({ error: "gho_token" }), "GitHub refused the code: unknown"],
])("reports that GitHub %s", async (_, answer, value) => {
  gitHubAnswer = answer;
  expect((await comesBack()).status).toBe(502);
  await sent();
  expect(sentry.items("event")).toMatchObject([{ payload: { tags: { operation: "github_failed" }, exception: { values: [{ type: "GitHubError", value }] } } }]);
  expect(itemsOf("trace_metric").map((metric) => attributeOf(metric, "meh.outcome"))).toEqual(["github_failed"]);
});

it("checks in around the cleanup, also when it fails", async () => {
  expect((await ask("/cron/cleanup", { headers: bearer(config.cronSecret) })).status).toBe(200);
  databaseFails = new Error(DATABASE_ADDRESS);
  expect((await ask("/cron/cleanup", { headers: bearer(config.cronSecret) })).status).toBe(503);
  await sent();
  const checkIns = sentry.items("check_in").map(({ payload }) => payload);
  const started = checkIns.filter(({ status }) => status === "in_progress").map(({ check_in_id }) => check_in_id);
  expect(new Set(started).size).toBe(2);
  expect(new Set(checkIns.filter(({ check_in_id }) => started.includes(check_in_id)).map(({ status }) => status))).toEqual(new Set(["in_progress", "ok", "error"]));
  for (const checkIn of checkIns) expect(checkIn).toMatchObject({ monitor_slug: "identity-cleanup", monitor_config: { checkin_margin: 60 } });
  expect(itemsOf("log").map((log) => log.body)).toEqual(["cleanup_finished"]);
});

it("says if the database answers, and nothing else", async () => {
  expect(await (await ask("/health")).json()).toEqual({ ok: true });
  databaseFails = new Error(DATABASE_ADDRESS);
  const down = await ask("/health");
  expect([down.status, await down.json()]).toEqual([503, { error: "temporarily_unavailable" }]);
  await sent();
  expect(itemsOf("span")).toEqual([]);
});

it("drops whatever else ends up in the SDK", async () => {
  const secret = "put-in-by-mistake";
  const request = new Request(`${ID}/health`);
  await traceRequest(request, "GET /authorize", async () => {
    sdk.setUser({ id: secret, email: secret, ip_address: secret });
    sdk.setTag("tag", secret);
    sdk.setContext("context", { secret });
    sdk.setExtra("extra", secret);
    sdk.setAttribute("attribute", secret);
    sdk.addBreadcrumb({ message: secret });
    sdk.startSpan({ name: "SELECT", attributes: { "url.full": secret, "http.request.header.cookie": secret } }, () => undefined);
    sdk.logger.info("service_started", { secret });
    sdk.metrics.count("sign_in", 1, { attributes: { secret } });
    sdk.captureMessage(secret);
    sdk.getCurrentScope().addAttachment({ filename: secret, data: secret });
    sdk.captureException(secret, { extra: { secret } });
    sdk.captureFeedback({ message: secret });
    return new Response();
  });
  expect(await sent()).not.toContain(secret);
  expect(new Set(sentry.items().map((item) => item.type))).toEqual(new Set(["event", "span", "log", "trace_metric"]));
});

it.each(["hangs", "refuses"] as const)("answers as fast when Sentry %s", async (behavior) => {
  sentry.behavior = behavior;
  databaseFails = new Error("down");
  const from = performance.now();
  for (let request = 0; request < 100; request++) expect((await ask("/health")).status).toBe(503);
  expect(performance.now() - from).toBeLessThan(4_000);
});
