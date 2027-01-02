import { createHmac } from "node:crypto";
import { gzipSync } from "node:zlib";
import { exportJWK, generateKeyPair, type JWTPayload, SignJWT } from "jose";
import { afterAll, beforeEach, describe, expect, it } from "vitest";
import type { Config } from "../src/config.ts";
import { type Database, migrate } from "../src/database.ts";
import { createSchema, ENDED_KEPT_MS, LINK_MS, MIGRATIONS, MOST_LIVE_LINKS, MOST_UPLOADS_AN_HOUR, UNUSED_BLOB_MS } from "../src/publications.ts";
import { MOST_REPORTS_A_DAY } from "../src/reports.ts";
import { type Report, sentryFeedback, parseDsn } from "../src/sentry_feedback.ts";
import { PublishingService } from "../src/service.ts";
import { testDatabase } from "./database.ts";
import { MemoryStore } from "./memory_store.ts";

const ORIGIN = "https://artifacts.example.com";
const ISSUER = "https://id.example.com";
const ADMIN = "admin-secret-0123456789abcdef0123456789";
const CRON = "cron-secret-0123456789abcdef01234567890";
const LEGACY_SECRET = "legacy-secret-0123456789abcdef";
const HOUR_MS = 60 * 60_000;
const { privateKey, publicKey } = await generateKeyPair("ML-DSA-65", { extractable: true });
const stranger = await generateKeyPair("ML-DSA-65", { extractable: true });
const jwk = { ...(await exportJWK(publicKey)), alg: "ML-DSA-65", kid: "one" };

const CONFIG: Config = {
  publicUrl: ORIGIN,
  allowedGitHubIds: "everyone",
  identity: { url: ISSUER, publicKeys: [jwk] },
  adminSecret: ADMIN,
  cronSecret: CRON,
  legacySecrets: [LEGACY_SECRET],
  isClosed: false,
};

const database = await testDatabase();
let store: MemoryStore;
let service: PublishingService;
let now: number;
let reported: Report[];
let reportsFail: boolean;

const sendReport = async (report: Report): Promise<void> => {
  if (reportsFail) throw new Error("Sentry answered 503");
  reported.push(report);
};

const start = async (config: Partial<Config> = {}): Promise<void> => {
  service = await PublishingService.start({ config: { ...CONFIG, ...config }, database, store, now: () => now, sendReport });
};

afterAll(() => database.close());
beforeEach(async () => {
  now = Date.now();
  store = new MemoryStore(() => now);
  reported = [];
  reportsFail = false;
  await start();
  for (const table of ["publications", "uploads", "suspended", "reports"]) await database.query(`DELETE FROM ${table}`);
});

const page = (text: string): Uint8Array<ArrayBuffer> => new Uint8Array(gzipSync(`<!doctype html><p>${text}</p>`));

interface TokenChanges {
  claims?: JWTPayload;
  header?: Record<string, unknown>;
  key?: CryptoKey;
}

function tokenOf(name: string, { claims, header, key = privateKey }: TokenChanges = {}): Promise<string> {
  const at = Math.floor(now / 1000);
  return new SignJWT({ iss: ISSUER, aud: ORIGIN, sub: `account-${name}`, client_id: "meh", login: name, github_id: name.length, iat: at, exp: at + 3600, ...claims })
    .setProtectedHeader({ alg: "ML-DSA-65", typ: "at+jwt", kid: "one", ...header })
    .sign(key);
}

interface Call {
  by?: string;
  token?: string;
  body?: Uint8Array<ArrayBuffer> | string;
  headers?: Record<string, string>;
}

async function call(method: string, path: string, { by, token, body, headers }: Call = {}) {
  const bearer = token ?? (by && (await tokenOf(by)));
  const response = await service.handle(
    new Request(`${ORIGIN}${path}`, { method, headers: { ...headers, ...(bearer ? { Authorization: `Bearer ${bearer}` } : {}) }, ...(body ? { body } : {}) }),
  );
  const isJson = response.headers.get("Content-Type")?.startsWith("application/json");
  return { status: response.status, headers: response.headers, json: isJson ? await response.json() : undefined, bytes: isJson ? undefined : Buffer.from(await response.arrayBuffer()) };
}

const publish = (by: string, text = "one", key?: string) =>
  call("POST", "/api/publish", { by, body: page(text), ...(key ? { headers: { "Idempotency-Key": key } } : {}) });
const moderate = (action: string, asked: Record<string, string>) => call("POST", `/admin/${action}`, { token: ADMIN, body: JSON.stringify(asked) });
const cleanUp = () => call("GET", "/api/cron/cleanup", { token: CRON });
const read = async (token: string): Promise<string | number> => {
  const found = await call("GET", `/b/${token}.bin`);
  return found.status === 200 ? found.bytes!.toString("base64") : found.status;
};
const shown = (text: string): string => Buffer.from(page(text)).toString("base64");
const legacyToken = (token: string): string => `v1.${createHmac("sha256", LEGACY_SECRET).update(`manage:v1:${token}`).digest("base64url")}`;
const LEGACY = "legacylegacylegacylega";
const putLegacy = (): void => void store.blobs.set(`v1/${LEGACY}.bin`, { body: page("old"), uploadedAt: new Date(now) });

describe("who may publish", () => {
  it("publishes, updates and unpublishes for its owner", async () => {
    const first = await publish("dana");
    expect(first).toMatchObject({ status: 201, json: { url: `${ORIGIN}/s/${first.json.token}`, expires_at_ms: now + LINK_MS } });
    expect(await read(first.json.token)).toBe(shown("one"));
    now += HOUR_MS;
    expect(await call("PUT", `/api/publish/${first.json.token}`, { by: "dana", body: page("two") })).toMatchObject({ status: 200, json: { expires_at_ms: now + LINK_MS } });
    expect(await read(first.json.token)).toBe(shown("two"));
    expect(await call("DELETE", `/api/publish/${first.json.token}`, { by: "dana" })).toMatchObject({ status: 200, json: { deleted: true } });
    expect(await read(first.json.token)).toBe(404);
    expect(await call("DELETE", `/api/publish/${first.json.token}`, { by: "dana" })).toMatchObject({ status: 200, json: { deleted: false } });
    expect(await call("PUT", `/api/publish/${first.json.token}`, { by: "dana", body: page("three") })).toMatchObject({ status: 404 });
  });

  it("refuses everyone who isn't signed in, also for an update or a takedown", async () => {
    const { json } = await publish("dana");
    for (const [method, path] of [["POST", "/api/publish"], ["PUT", `/api/publish/${json.token}`], ["DELETE", `/api/publish/${json.token}`]] as const) {
      expect(await call(method, path, method === "DELETE" ? {} : { body: page("x") })).toMatchObject({ status: 401, json: { code: "sign_in_needed" } });
    }
  });

  it("lets nobody else change a link", async () => {
    const { json } = await publish("dana");
    expect(await call("PUT", `/api/publish/${json.token}`, { by: "robin", body: page("x") })).toMatchObject({ status: 403, json: { code: "other_owner" } });
    expect(await call("DELETE", `/api/publish/${json.token}`, { by: "robin" })).toMatchObject({ status: 403, json: { code: "other_owner" } });
    expect(await read(json.token)).toBe(shown("one"));
  });

  it.each<[string, () => TokenChanges]>([
    ["for another service", () => ({ claims: { aud: "https://other.example.com" } })],
    ["for several services", () => ({ claims: { aud: [ORIGIN, "https://other.example.com"] } })],
    ["from another issuer", () => ({ claims: { iss: "https://evil.example.com" } })],
    ["of another client", () => ({ claims: { client_id: "other" } })],
    ["that ended", () => ({ claims: { iat: Math.floor(now / 1000) - 7200, exp: Math.floor(now / 1000) - 3600 } })],
    ["that lasts too long", () => ({ claims: { exp: Math.floor(now / 1000) + 7200 } })],
    ["of another type", () => ({ header: { typ: "JWT" } })],
    ["signed by another key", () => ({ key: stranger.privateKey })],
    ["without an account", () => ({ claims: { sub: "" } })],
  ])("refuses a token %s", async (_, changes) => {
    expect(await call("POST", "/api/publish", { token: await tokenOf("dana", changes()), body: page("x") })).toMatchObject({ status: 401, json: { code: "signed_out" } });
    expect(store.blobs.size).toBe(0);
  });

  it("refuses a classical signature and no signature", async () => {
    const classical = await generateKeyPair("ES256");
    const signed = await tokenOf("dana", { header: { alg: "ES256" }, key: classical.privateKey });
    const [, payload] = signed.split(".");
    const unsigned = `${Buffer.from(JSON.stringify({ alg: "none", typ: "at+jwt", kid: "one" })).toString("base64url")}.${payload}.`;
    for (const token of [signed, unsigned, "nonsense"]) expect(await call("GET", "/api/me", { token })).toMatchObject({ status: 401 });
  });

  it("says it can't check a token of a newer key, so nobody is signed out for it", async () => {
    expect(await call("POST", "/api/publish", { token: await tokenOf("dana", { header: { kid: "two" } }), body: page("x") })).toMatchObject({
      status: 403,
      json: { code: "unknown_signing_key" },
    });
  });

  it("says who is signed in, also once they're suspended", async () => {
    await moderate("suspend", { account: "account-dana", reason: "spam" });
    expect(await call("GET", "/api/me", { by: "dana" })).toMatchObject({ status: 200, json: { login: "dana" } });
  });

  it("lets only listed accounts publish on somebody's own server", async () => {
    await start({ allowedGitHubIds: new Set(["dana".length]) });
    expect(await publish("dana")).toMatchObject({ status: 201 });
    expect(await publish("robin")).toMatchObject({ status: 403, json: { code: "not_allowed" } });
  });

  it("takes nothing while it's closed, but lets links go", async () => {
    const { json } = await publish("dana");
    await start({ isClosed: true });
    expect(await publish("dana", "two")).toMatchObject({ status: 403, json: { code: "closed" } });
    expect(await call("DELETE", `/api/publish/${json.token}`, { by: "dana" })).toMatchObject({ status: 200 });
  });

  it.each([
    ["empty", new Uint8Array(), 400],
    ["not compressed", new Uint8Array(Buffer.from("<!doctype html><p>x</p>")), 400],
    ["not a page", new Uint8Array(gzipSync("hello")), 400],
    ["too large once unpacked", new Uint8Array(gzipSync(Buffer.alloc(9 * 1024 * 1024, 32))), 413],
    ["too large", new Uint8Array(4_000_000), 413],
  ])("refuses a body that's %s", async (_, body, status) => {
    expect(await call("POST", "/api/publish", { by: "dana", body })).toMatchObject({ status });
    expect(store.blobs.size).toBe(0);
  });
});

describe("repeats and limits", () => {
  const KEY = "0123456789abcdef";

  it("answers a repeated request with the same link", async () => {
    const first = await publish("dana", "one", KEY);
    const again = await publish("dana", "one", KEY);
    expect(again).toMatchObject({ status: 200, json: first.json });
    expect([first, again].map(({ headers }) => headers.get("X-Meh-Idempotent"))).toEqual(["1", "1"]);
    expect((await publish("dana", "no key")).headers.get("X-Meh-Idempotent")).toBeNull();
    expect(await publish("dana", "two", KEY)).toMatchObject({ status: 409, json: { code: "key_reused" } });
    const other = await publish("robin", "one", KEY);
    expect(other.status).toBe(201);
    expect(other.json.token).not.toBe(first.json.token);
    expect(await call("POST", "/api/publish", { by: "dana", body: page("x"), headers: { "Idempotency-Key": "short" } })).toMatchObject({ status: 400 });
  });

  it("makes one link of two requests at the same time", async () => {
    const both = await Promise.all([publish("dana", "one", KEY), publish("dana", "one", KEY)]);
    expect(both[0].json.token).toBe(both[1].json.token);
    now += UNUSED_BLOB_MS;
    await cleanUp();
    expect(store.blobs.size).toBe(1);
  });

  it("publishes again for a request whose link its owner took down", async () => {
    const first = await publish("dana", "one", KEY);
    await call("DELETE", `/api/publish/${first.json.token}`, { by: "dana" });
    const again = await publish("dana", "one", KEY);
    expect(again.status).toBe(201);
    expect(await read(again.json.token)).toBe(shown("one"));
  });

  it("never publishes again what we took down", async () => {
    const first = await publish("dana", "one", KEY);
    await moderate("remove", { token: first.json.token, reason: "phishing" });
    expect(await publish("dana", "one", KEY)).toMatchObject({ status: 410, json: { code: "taken_down" } });
  });

  it("extends an unchanged link without another upload", async () => {
    const { json } = await publish("dana");
    now += HOUR_MS;
    const extended = await call("PUT", `/api/publish/${json.token}`, { by: "dana", body: page("one") });
    expect(extended).toMatchObject({ status: 200, json: { expires_at_ms: now + LINK_MS } });
    expect(store.blobs.size).toBe(1);
  });

  it("limits how often an account uploads", async () => {
    const first = await publish("dana", "first", KEY);
    for (let i = 1; i < MOST_UPLOADS_AN_HOUR; i++) expect((await publish("dana", `${i}`)).status).toBe(201);
    expect(await publish("dana", "more")).toMatchObject({ status: 429, json: { code: "too_many_uploads" } });
    expect(await publish("dana", "first", KEY)).toMatchObject({ status: 200, json: { token: first.json.token } });
    expect(await publish("robin")).toMatchObject({ status: 201 });
    now += HOUR_MS + 1;
    expect(await publish("dana", "more")).toMatchObject({ status: 201 });
  });

  it("limits how many links an account has", async () => {
    await publish("dana");
    await database.query(
      `INSERT INTO publications (token, account, login, created_at, updated_at, expires_at)
       SELECT 'made-' || n, 'account-dana', 'dana', $1, $1, $2 FROM generate_series(2, ${MOST_LIVE_LINKS}) AS n`,
      [new Date(now), new Date(now + LINK_MS)],
    );
    expect(await publish("dana", "more")).toMatchObject({ status: 429, json: { code: "too_many_links" } });
    await database.query("UPDATE publications SET expires_at = $1 WHERE token = 'made-2'", [new Date(now - 1)]);
    expect(await publish("dana", "more")).toMatchObject({ status: 201 });
  });
});

describe("taking down", () => {
  it("says who published a link, and removes it for good", async () => {
    const { json } = await publish("dana");
    expect(await moderate("who", { token: json.token })).toMatchObject({
      status: 200,
      json: { link: { login: "dana", removed_at: null }, account: { id: "account-dana", live_links: 1, is_suspended: false } },
    });
    expect(await moderate("remove", { token: json.token, reason: "phishing" })).toMatchObject({
      status: 200,
      json: { link: { removed_by: "operator", reason: "phishing" }, account: { live_links: 0, blobs_left: 0 } },
    });
    expect(await read(json.token)).toBe(404);
    expect(store.blobs.size).toBe(0);
    for (const method of ["PUT", "DELETE"]) {
      const answer = await call(method, `/api/publish/${json.token}`, { by: "dana", ...(method === "PUT" ? { body: page("x") } : {}) });
      expect(answer).toMatchObject({ status: 410, json: { code: "taken_down" } });
    }
  });

  it("removes all links of a suspended account, and they stay gone", async () => {
    const links = [await publish("dana", "one"), await publish("dana", "two")];
    const kept = await publish("robin");
    expect(await moderate("suspend", { token: links[0]!.json.token, reason: "malware" })).toMatchObject({ json: { account: { live_links: 0, is_suspended: true, blobs_left: 0 } } });
    for (const link of links) expect(await read(link.json.token)).toBe(404);
    expect(await read(kept.json.token)).toBe(shown("one"));
    expect(await publish("dana")).toMatchObject({ status: 403, json: { code: "suspended" } });
    await moderate("unsuspend", { account: "account-dana" });
    for (const link of links) expect(await read(link.json.token)).toBe(404);
    expect(await publish("dana")).toMatchObject({ status: 201 });
  });

  it("keeps somebody suspended who signs in again as a new account", async () => {
    const link = await publish("dana");
    await moderate("suspend", { token: link.json.token, reason: "malware" });
    const again = await tokenOf("dana", { claims: { sub: "account-new" } });
    expect(await call("POST", "/api/publish", { token: again, body: page("one") })).toMatchObject({ status: 403, json: { code: "suspended" } });
    await database.query("UPDATE suspended SET github_id = NULL");
    await moderate("suspend", { token: link.json.token, reason: "malware" });
    expect(await call("POST", "/api/publish", { token: again, body: page("one") })).toMatchObject({ status: 403, json: { code: "suspended" } });
    await moderate("unsuspend", { token: link.json.token });
    expect(await call("POST", "/api/publish", { token: again, body: page("one") })).toMatchObject({ status: 201 });
    await moderate("suspend", { token: link.json.token, reason: "malware" });
    expect(await moderate("who", { account: "account-new" })).toMatchObject({ json: { account: { is_suspended: true } } });
    expect(await moderate("unsuspend", { account: "account-new" })).toMatchObject({ json: { account: { is_suspended: false } } });
    expect(await publish("dana")).toMatchObject({ status: 201 });
  });

  it("keeps somebody suspended by their GitHub account who never published", async () => {
    const { json } = await publish("dana");
    const { github_id } = (await moderate("who", { token: json.token })).json.link;
    await database.query("DELETE FROM publications");
    await moderate("suspend", { account: "account-old", github_id, reason: "malware" });
    expect(await publish("dana")).toMatchObject({ status: 403, json: { code: "suspended" } });
    expect(await publish("robin")).toMatchObject({ status: 201 });
    await moderate("unsuspend", { account: "account-dana", github_id });
    expect(await publish("dana")).toMatchObject({ status: 201 });
  });

  it("publishes nothing for someone who's suspended during the upload", async () => {
    store.beforePut = async () => void (await moderate("suspend", { account: "account-dana", reason: "malware" }));
    expect(await publish("dana")).toMatchObject({ status: 403, json: { code: "suspended" } });
    now += UNUSED_BLOB_MS;
    await cleanUp();
    expect(store.blobs.size).toBe(0);
  });

  it("doesn't bring back a link that's removed during an update", async () => {
    const { json } = await publish("dana");
    store.beforePut = async () => void (await moderate("remove", { token: json.token, reason: "malware" }));
    expect(await call("PUT", `/api/publish/${json.token}`, { by: "dana", body: page("two") })).toMatchObject({ status: 410 });
    expect(await read(json.token)).toBe(404);
  });

  it("hides a link at once if its blob can't be deleted, says so, and deletes it later", async () => {
    const { json } = await publish("dana");
    store.deleteFails = true;
    expect(await moderate("remove", { token: json.token, reason: "malware" })).toMatchObject({ json: { account: { blobs_left: 1 } } });
    expect(await read(json.token)).toBe(404);
    store.deleteFails = false;
    await cleanUp();
    expect(store.blobs.size).toBe(0);
    expect(await moderate("who", { token: json.token })).toMatchObject({ json: { account: { blobs_left: 0 } } });
  });

  it("needs the secret, a link that exists and a reason", async () => {
    const { json } = await publish("dana");
    for (const action of ["who", "remove", "suspend", "unsuspend"]) {
      expect(await call("POST", `/admin/${action}`, { by: "dana", body: JSON.stringify({ token: json.token, reason: "x" }) })).toMatchObject({ status: 401 });
    }
    expect(await moderate("remove", { token: json.token })).toMatchObject({ status: 400 });
    expect(await moderate("suspend", { token: json.token })).toMatchObject({ status: 400 });
    expect(await moderate("remove", { token: "nosuchtokennosuchtoken", reason: "x" })).toMatchObject({ status: 404 });
    expect(await read(json.token)).toBe(shown("one"));
  });
});

describe("the database", () => {
  it("knows the GitHub account of who's suspended already", async () => {
    const dropAll = () => database.query("DROP TABLE publications, uploads, suspended, reports, publishing_schema_version CASCADE");
    await dropAll();
    await migrate(database, 1, "publishing_schema_version", MIGRATIONS.slice(0, 1));
    await database.query("INSERT INTO publications (token, account, login, github_id, created_at, updated_at, expires_at) VALUES ('t', 'a', 'dana', 4, now(), now(), now())");
    await database.query("INSERT INTO suspended (account, reason, suspended_at) VALUES ('a', 'spam', now()), ('b', 'spam', now())");
    await migrate(database, 1, "publishing_schema_version", MIGRATIONS);
    const rows = await database.query<{ account: string; github_id: unknown }>("SELECT account, github_id FROM suspended ORDER BY account");
    expect(rows.map(({ account, github_id }) => [account, github_id === null ? null : Number(github_id)])).toEqual([["a", 4], ["b", null]]);
    await dropAll();
    await createSchema(database);
  });
});

describe("blobs", () => {
  it("keeps the earlier page when an upload fails", async () => {
    const { json } = await publish("dana");
    store.beforePut = () => Promise.reject(new Error("The blob store is down"));
    expect(await call("PUT", `/api/publish/${json.token}`, { by: "dana", body: page("two") })).toMatchObject({ status: 503, json: { code: "unavailable" } });
    expect(await read(json.token)).toBe(shown("one"));
  });

  it("deletes a replaced blob only once nobody can still be reading it", async () => {
    const { json } = await publish("dana");
    now += HOUR_MS;
    await call("PUT", `/api/publish/${json.token}`, { by: "dana", body: page("two") });
    await cleanUp();
    expect(store.blobs.size).toBe(2);
    now += UNUSED_BLOB_MS;
    await cleanUp();
    expect(store.blobs.size).toBe(1);
    expect(await read(json.token)).toBe(shown("two"));
  });

  it("refuses to finish an upload whose blob was cleaned up", async () => {
    store.beforePut = async () => {
      now += UNUSED_BLOB_MS;
      await cleanUp();
    };
    expect(await publish("dana")).toMatchObject({ status: 409, json: { code: "try_again" } });
    expect(store.blobs.size).toBe(0);
  });

  it("deletes a page that arrived after its cleanup later, if that fails at first", async () => {
    store.beforePut = async () => {
      now += UNUSED_BLOB_MS;
      await cleanUp();
      store.deleteFails = true;
    };
    expect(await publish("dana")).toMatchObject({ status: 503 });
    expect(store.blobs.size).toBe(1);
    store.deleteFails = false;
    await cleanUp();
    expect(store.blobs.size).toBe(0);
  });

  it("drops a link after 30 days, and its record 90 days later", async () => {
    const { json } = await publish("dana");
    now += LINK_MS;
    expect(await read(json.token)).toBe(404);
    now += HOUR_MS + 1;
    await cleanUp();
    expect(store.blobs.size).toBe(0);
    expect(await moderate("who", { token: json.token })).toMatchObject({ status: 200, json: { link: { login: "dana" } } });
    now += ENDED_KEPT_MS;
    await cleanUp();
    expect(await moderate("who", { token: json.token })).toMatchObject({ status: 404 });
  });

  it("has one address for each page, so a cache can't be avoided", async () => {
    const { token } = (await publish("dana")).json;
    expect((await call("GET", `/b/${token}.bin`)).status).toBe(200);
    expect((await call("GET", `/b/${token}.bin?n=1`)).status).toBe(404);
    expect((await call("GET", `/b/${token}.bin?`)).status).toBe(404);
    expect((await call("GET", `/b/${token}`)).status).toBe(404);
  });

  it("caches only a page that's there", async () => {
    const { json } = await publish("dana");
    expect((await call("GET", `/b/${json.token}.bin`)).headers.get("Cache-Control")).toContain("s-maxage=60");
    expect((await call("GET", "/b/nosuchtokennosuchtoken")).headers.get("Cache-Control")).toBe("no-store");
  });

  it("cleans up only for who has the secret", async () => {
    expect(await call("GET", "/api/cron/cleanup", { token: "wrong" })).toMatchObject({ status: 401 });
    expect(await call("POST", "/api/cron/cleanup", { token: CRON })).toMatchObject({ status: 200 });
  });
});

describe("reports", () => {
  const report = (asked: Record<string, unknown>) => call("POST", "/api/report", { body: JSON.stringify(asked) });

  it("sends what somebody wrote with the link, without a sign-in", async () => {
    const { json } = await publish("dana");
    expect(await report({ token: json.token, message: " It asks for my password ", email: "sam@example.com" })).toMatchObject({ status: 200 });
    expect(await report({ token: json.token, message: "Spam", email: "" })).toMatchObject({ status: 200 });
    const link = `${ORIGIN}/s/${json.token}`;
    expect(reported).toEqual([{ link, message: "It asks for my password", email: "sam@example.com" }, { link, message: "Spam" }]);
  });

  it("takes them for a page that's shared only, from before sign-ins too", async () => {
    await putLegacy();
    expect(await report({ token: LEGACY, message: "Spam" })).toMatchObject({ status: 200 });
    const { json } = await publish("dana");
    await call("DELETE", `/api/publish/${json.token}`, { by: "dana" });
    expect(await report({ token: json.token, message: "Spam" })).toMatchObject({ status: 404 });
    expect(await report({ token: "nosuchtokennosuchtoken", message: "Spam" })).toMatchObject({ status: 404 });
    expect(reported).toHaveLength(1);
  });

  it("limits them for each link and day, and doesn't count one that failed", async () => {
    const { json } = await publish("dana");
    reportsFail = true;
    expect(await report({ token: json.token, message: "Spam" })).toMatchObject({ status: 503, json: { error: "Couldn’t send report. Try again in a minute." } });
    reportsFail = false;
    const all = await Promise.all(Array.from({ length: MOST_REPORTS_A_DAY + 2 }, () => report({ token: json.token, message: "Spam" })));
    expect(all.filter((one) => one.status === 429)).toHaveLength(2);
    now += 24 * HOUR_MS + 1;
    await cleanUp();
    expect(await database.query("SELECT 1 FROM reports")).toEqual([]);
    expect(await report({ token: json.token, message: "Spam" })).toMatchObject({ status: 200 });
  });

  it.each([
    ["nothing to say", { message: " " }],
    ["too much to say", { message: "x".repeat(2001) }],
    ["something that isn't an email address", { message: "Spam", email: "sam" }],
  ])("refuses one with %s", async (_, asked) => {
    const { json } = await publish("dana");
    expect(await report({ token: json.token, ...asked })).toMatchObject({ status: 400 });
  });

  it("go to Sentry as user feedback", async () => {
    const asked: [string, RequestInit][] = [];
    const fetcher = (async (url: string, init: RequestInit) => {
      asked.push([url, init]);
      return new Response(null, { status: asked.length === 1 ? 200 : 429 });
    }) as unknown as typeof fetch;
    const send = sentryFeedback(parseDsn("https://key1@o1.ingest.us.sentry.io/42"), () => now, fetcher);
    await send({ link: "https://a.example/s/x", message: "Spam\n{}", email: "sam@example.com" });
    const [url, { headers, body }] = asked[0]!;
    expect(url).toBe("https://o1.ingest.us.sentry.io/api/42/envelope/");
    expect(headers).toMatchObject({ "X-Sentry-Auth": expect.stringContaining("sentry_key=key1") });
    const [envelope, item, event] = String(body).split("\n").map((line) => JSON.parse(line));
    expect(item).toEqual({ type: "feedback" });
    expect(event).toMatchObject({ event_id: envelope.event_id, contexts: { feedback: { message: "Spam\n{}", url: "https://a.example/s/x", contact_email: "sam@example.com" } } });
    await expect(send({ link: "x", message: "Spam" })).rejects.toThrow("Sentry answered 429");
  });
});

describe("links from before sign-ins", () => {
  beforeEach(putLegacy);

  it("serves them for 30 days", async () => {
    expect(await read(LEGACY)).toBe(shown("old"));
    now += LINK_MS;
    expect(await read(LEGACY)).toBe(404);
    await cleanUp();
    expect(store.blobs.size).toBe(0);
  });

  it("takes one down for its manage token, from an old meh and a new one", async () => {
    expect(await call("DELETE", `/api/publish/${LEGACY}`, { token: legacyToken("other") })).toMatchObject({ status: 403 });
    expect(await call("DELETE", `/api/publish/${LEGACY}`, { token: legacyToken(LEGACY) })).toMatchObject({ status: 200, json: { deleted: true } });
    putLegacy();
    expect(await call("DELETE", `/api/publish/${LEGACY}`, { by: "dana", headers: { "X-Manage-Token": legacyToken(LEGACY) } })).toMatchObject({ json: { deleted: true } });
    expect(await read(LEGACY)).toBe(404);
  });

  it("never says one is gone while it's there, and doesn't update it", async () => {
    expect(await call("DELETE", `/api/publish/${LEGACY}`, { by: "dana" })).toMatchObject({ status: 403, json: { code: "other_owner" } });
    expect(await call("PUT", `/api/publish/${LEGACY}`, { token: legacyToken(LEGACY), body: page("x") })).toMatchObject({ status: 401, json: { code: "sign_in_needed" } });
  });

  it("can be removed by us, but has nobody to suspend", async () => {
    expect(await moderate("who", { token: LEGACY })).toMatchObject({ json: { link: { is_legacy: true }, account: null } });
    expect(await moderate("suspend", { token: LEGACY, reason: "x" })).toMatchObject({ status: 409 });
    store.deleteFails = true;
    expect(await moderate("remove", { token: LEGACY, reason: "malware" })).toMatchObject({ status: 503 });
    expect(await read(LEGACY)).toBe(404);
    store.deleteFails = false;
    expect(await moderate("remove", { token: LEGACY, reason: "malware" })).toMatchObject({ status: 200 });
    expect(store.blobs.size).toBe(0);
  });
});
