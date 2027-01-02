import { createHash } from "node:crypto";
import { calculateJwkThumbprint, decodeProtectedHeader, exportJWK, generateKeyPair, importJWK, jwtVerify } from "jose";
import { afterAll, beforeEach, describe, expect, it } from "vitest";
import { MIGRATIONS } from "../src/accounts.ts";
import type { Config } from "../src/config.ts";
import { type Database, migrate } from "../src/database.ts";
import { IdentityService } from "../src/service.ts";
import { isRealPostgres, testDatabase } from "./database.ts";

const ID = "https://id.meh.tools";
const RESOURCE = "https://mehusercontent.com";
const REDIRECT = "http://127.0.0.1:5000/auth/callback";
const VERIFIER = "v".repeat(43);
const DAY = 24 * 60 * 60_000;
const challenge = createHash("sha256").update(VERIFIER).digest("base64url");

const made = await generateKeyPair("ML-DSA-65", { extractable: true });
const publicJwk = await exportJWK(made.publicKey);
const kid = await calculateJwkThumbprint(publicJwk);
const config: Config = {
  publicUrl: ID,
  serverSecret: "s".repeat(40),
  signingKey: JSON.stringify({ ...(await exportJWK(made.privateKey)), alg: "ML-DSA-65", kid }),
  githubClientId: "github-client",
  githubClientSecret: "github-secret",
  adminSecret: "a".repeat(40),
  cronSecret: "c".repeat(40),
};

const database = await testDatabase();
let service: IdentityService;
let nowMs: number;
let dana: { id: number; login: string; created_at: string };
let gitHub: { asked: { url: string; body: URLSearchParams | undefined }[]; isDown: boolean };
let nextUser = 1000;

const fetcher = (async (url: string, init?: RequestInit) => {
  gitHub.asked.push({ url, body: init?.body as URLSearchParams | undefined });
  if (gitHub.isDown) throw new TypeError("fetch failed");
  return Response.json(url.endsWith("/access_token") ? { access_token: "gho_dana" } : dana);
}) as unknown as typeof fetch;

afterAll(() => database.close());
beforeEach(async () => {
  nowMs = Date.UTC(2027, 0, 1);
  dana = { id: nextUser++, login: "dana", created_at: "2015-01-01T00:00:00Z" };
  gitHub = { asked: [], isDown: false };
  service = await IdentityService.start({ config, database, fetcher, now: () => nowMs });
});

const ask = (path: string, init?: RequestInit): Promise<Response> => service.handle(new Request(`${ID}${path}`, init));
const post = (path: string, fields: Record<string, string>): Promise<Response> => ask(path, { method: "POST", body: new URLSearchParams(fields) });
const admin = (path: string, body: unknown, secret = config.adminSecret): Promise<Response> =>
  ask(path, { method: "POST", headers: { Authorization: `Bearer ${secret}` }, body: JSON.stringify(body) });

const request = {
  response_type: "code",
  client_id: "meh",
  redirect_uri: REDIRECT,
  state: "gateway-state",
  code_challenge: challenge,
  code_challenge_method: "S256",
  resource: RESOURCE,
};
const authorize = (changed: Record<string, string> = {}, more = ""): Promise<Response> =>
  ask(`/authorize?${new URLSearchParams({ ...request, ...changed })}${more}`);

async function opens(changed: Record<string, string> = {}): Promise<{ cookie: string; gitHubUrl: URL }> {
  const page = await authorize(changed);
  expect(page.status).toBe(200);
  const link = /<a [^>]*href="([^"]+)"/.exec(await page.text())![1]!.replaceAll("&amp;", "&");
  return { cookie: page.headers.get("Set-Cookie")!.split(";")[0]!, gitHubUrl: new URL(link) };
}

async function comesBack(changed: Record<string, string> = {}): Promise<Response> {
  const { cookie, gitHubUrl } = await opens(changed);
  const answer = new URLSearchParams({ code: "github-code", state: gitHubUrl.searchParams.get("state")! });
  return ask(`/callback?${answer}`, { headers: { Cookie: `other=1; ${cookie}` } });
}

async function code(changed: Record<string, string> = {}): Promise<string> {
  const back = await comesBack(changed);
  expect(back.status).toBe(302);
  return new URL(back.headers.get("Location")!).searchParams.get("code")!;
}

const exchange = (its: string, changed: Record<string, string> = {}): Promise<Response> =>
  post("/token", { grant_type: "authorization_code", client_id: "meh", code: its, code_verifier: VERIFIER, redirect_uri: REDIRECT, resource: RESOURCE, ...changed });
const renew = (refresh: string, changed: Record<string, string> = {}): Promise<Response> =>
  post("/token", { grant_type: "refresh_token", client_id: "meh", refresh_token: refresh, resource: RESOURCE, ...changed });

interface Tokens {
  access_token: string;
  refresh_token: string;
  expires_in: number;
  user: { id: string; name: string };
}
async function granted(answer: Response | Promise<Response>): Promise<Tokens> {
  const its = await answer;
  expect(its.status).toBe(200);
  return (await its.json()) as Tokens;
}
async function refuses(answer: Response | Promise<Response>, error = "invalid_grant"): Promise<void> {
  expect(await (await answer).json()).toEqual({ error });
}

describe("signing in", () => {
  it("gives the gateway a token for one service, signed with ML-DSA-65", async () => {
    const tokens = await granted(exchange(await code()));
    expect(decodeProtectedHeader(tokens.access_token)).toEqual({ alg: "ML-DSA-65", typ: "at+jwt", kid });
    const key = await importJWK(publicJwk, "ML-DSA-65");
    const { payload } = await jwtVerify(tokens.access_token, key, { currentDate: new Date(nowMs) });
    expect(payload).toMatchObject({ iss: ID, aud: RESOURCE, client_id: "meh", login: "dana", github_id: dana.id, sub: tokens.user.id });
    expect(payload.exp! - payload.iat!).toBe(3600);
    expect(tokens).toMatchObject({ expires_in: 3600, user: { name: "dana" } });
  });

  it("comes back with the gateway's state and who answers", async () => {
    const back = new URL((await comesBack()).headers.get("Location")!);
    expect(back.origin + back.pathname).toBe(REDIRECT);
    expect(back.searchParams.get("state")).toBe("gateway-state");
    expect(back.searchParams.get("iss")).toBe(ID);
  });

  it("keeps one person's ID when they rename themselves", async () => {
    const before = await granted(exchange(await code()));
    dana.login = "dana-dev";
    const after = await granted(exchange(await code()));
    expect(after.user).toEqual({ id: before.user.id, name: "dana-dev" });
  });

  it("binds GitHub's answer to its own verifier", async () => {
    const { gitHubUrl } = await opens();
    await code();
    const sent = gitHub.asked[0]!.body!.get("code_verifier")!;
    expect(sent).not.toBe(VERIFIER);
    expect(gitHubUrl.searchParams.get("code_challenge_method")).toBe("S256");
    expect(gitHubUrl.searchParams.get("scope")).toBeNull();
  });

  it("lets somebody choose another GitHub account", async () => {
    expect((await opens()).gitHubUrl.searchParams.get("prompt")).toBeNull();
    const { gitHubUrl } = await opens({ prompt: "select_account", force_prompt: "true" });
    expect(gitHubUrl.searchParams.get("prompt")).toBe("select_account");
  });

  it.each([
    ["another client", { client_id: "other" }],
    ["another response", { response_type: "token" }],
    ["no S256", { code_challenge_method: "plain" }],
    ["a short challenge", { code_challenge: "abc" }],
    ["another host", { redirect_uri: "https://evil.dev/auth/callback" }],
    ["a host that only begins right", { redirect_uri: "http://127.0.0.1:5000@evil.dev/auth/callback" }],
    ["another path", { redirect_uri: "http://127.0.0.1:5000/other" }],
    ["an impossible port", { redirect_uri: "http://127.0.0.1:99999/auth/callback" }],
    ["a service without https", { resource: "http://mehusercontent.com" }],
    ["a service with a path", { resource: "https://mehusercontent.com/" }],
    ["a private service", { resource: "https://192.168.0.1" }],
    ["a service in capitals", { resource: "https://MEHusercontent.com" }],
    ["a service with a port", { resource: "https://mehusercontent.com:444" }],
  ])("shows an error and goes nowhere for %s", async (_, changed) => {
    const page = await authorize(changed);
    expect(page.status).toBe(400);
    expect(page.headers.get("Location")).toBeNull();
    expect(page.headers.get("Set-Cookie")).toBeNull();
  });

  it("refuses a second service in one request", async () => {
    expect((await authorize({}, "&resource=https%3A%2F%2Fevil.dev")).status).toBe(400);
    expect((await authorize({}, `&redirect_uri=${encodeURIComponent(REDIRECT)}`)).status).toBe(400);
  });

  it("can't be framed and keeps its cookie to itself", async () => {
    const page = await authorize();
    expect(page.headers.get("Content-Security-Policy")).toContain("frame-ancestors 'none'");
    expect(page.headers.get("Set-Cookie")).toMatch(/^__Host-meh-sign-in=[\w-]+; Path=\/; Secure; HttpOnly; SameSite=Lax; Max-Age=600$/);
  });

  it("needs the cookie, the state and the time it was given", async () => {
    const { cookie, gitHubUrl } = await opens();
    const state = gitHubUrl.searchParams.get("state")!;
    const back = (its: string, headers?: HeadersInit): Promise<Response> => ask(`/callback?code=c&state=${its}`, { headers });
    expect((await back(state)).status).toBe(400);
    expect((await back("other", { Cookie: cookie })).status).toBe(400);
    expect((await back(state, { Cookie: `${cookie.slice(0, -4)}AAAA` })).status).toBe(400);
    nowMs += 11 * 60_000;
    expect((await back(state, { Cookie: cookie })).status).toBe(400);
    expect(gitHub.asked).toEqual([]);
  });

  it("tells the gateway if somebody says no at GitHub", async () => {
    const { cookie, gitHubUrl } = await opens();
    const back = await ask(`/callback?error=access_denied&state=${gitHubUrl.searchParams.get("state")}`, { headers: { Cookie: cookie } });
    expect(new URL(back.headers.get("Location")!).searchParams.get("error")).toBe("access_denied");
    expect(back.headers.get("Set-Cookie")).toContain("Max-Age=0");
  });

  it("says so when GitHub is down", async () => {
    gitHub.isDown = true;
    const page = await comesBack();
    expect(page.status).toBe(502);
    expect(await page.text()).toContain("GitHub didn’t respond");
  });

  it("refuses a GitHub account younger than 7 days", async () => {
    dana.created_at = new Date(nowMs - 7 * DAY + 1000).toISOString();
    const page = await comesBack();
    expect(page.status).toBe(403);
    expect(await page.text()).toContain("too new");
    nowMs += 1000;
    expect((await comesBack()).status).toBe(302);
  });
});

describe("a code", () => {
  it("works for a minute, with its verifier, place and service", async () => {
    const its = await code();
    await refuses(exchange(its, { code_verifier: "w".repeat(43) }));
    await refuses(exchange(its, { redirect_uri: "http://127.0.0.1:5001/auth/callback" }));
    await refuses(exchange(its, { resource: "https://evil.dev" }));
    await granted(exchange(its));
    const late = await code();
    nowMs += 60_000;
    await refuses(exchange(late));
  });

  it("ends what it gave when it's used again", async () => {
    const its = await code();
    const { refresh_token } = await granted(exchange(its));
    await refuses(exchange(its));
    await refuses(renew(refresh_token));
  });

  it("gives one sign-in to many who ask at once", async () => {
    const its = await code();
    const answers = await Promise.all(Array.from({ length: 5 }, () => exchange(its)));
    expect(answers.filter((answer) => answer.status === 200)).toHaveLength(1);
  });
});

describe("renewing", () => {
  it("gives another token each time, for 30 days since the last", async () => {
    let { refresh_token } = await granted(exchange(await code()));
    for (let renewal = 0; renewal < 6; renewal++) {
      nowMs += 29 * DAY;
      const next = await granted(renew(refresh_token));
      expect(next.refresh_token).not.toBe(refresh_token);
      refresh_token = next.refresh_token;
    }
    nowMs += 30 * DAY;
    await refuses(renew(refresh_token));
  });

  it("works again after a lost answer, also more than once", async () => {
    const { refresh_token } = await granted(exchange(await code()));
    await granted(renew(refresh_token));
    await granted(renew(refresh_token));
    const { refresh_token: arrived } = await granted(renew(refresh_token));
    await granted(renew(arrived));
  });

  it("takes the previous token for a day after it was first replaced", async () => {
    const { refresh_token } = await granted(exchange(await code()));
    await granted(renew(refresh_token));
    nowMs += DAY - 1000;
    const { refresh_token: latest } = await granted(renew(refresh_token));
    nowMs += 1000;
    await refuses(renew(refresh_token));
    await refuses(renew(latest));
  });

  it("takes a token again that an older version of this service replaced", async () => {
    const { refresh_token } = await granted(exchange(await code()));
    const [id] = refresh_token.split(".");
    await database.query("UPDATE grants SET previous_secret = secret, secret = 'lost' WHERE id = $1", [id]);
    await granted(renew(refresh_token));
    nowMs += DAY;
    await refuses(renew(refresh_token));
  });

  it("ends the sign-in when an older token is used", async () => {
    const { refresh_token: first } = await granted(exchange(await code()));
    const { refresh_token: second } = await granted(renew(first));
    const { refresh_token: third } = await granted(renew(second));
    await refuses(renew(first));
    await refuses(renew(third));
  });

  it("leaves one usable token when two ask at once", async () => {
    const { refresh_token } = await granted(exchange(await code()));
    const both = await Promise.all([granted(renew(refresh_token)), granted(renew(refresh_token))]);
    const works = [];
    for (const its of both) works.push((await renew(its.refresh_token)).status);
    expect(works.sort()).not.toEqual([200, 200]);
  });

  it("never turns into a token for another service", async () => {
    const { refresh_token } = await granted(exchange(await code()));
    await refuses(renew(refresh_token, { resource: "https://evil.dev" }));
    await granted(renew(refresh_token));
  });

  it("ends when it's revoked", async () => {
    const { refresh_token } = await granted(exchange(await code()));
    await post("/revoke", { token: `${refresh_token.split(".")[0]}.guess` });
    const { refresh_token: next } = await granted(renew(refresh_token));
    expect((await post("/revoke", { token: next, token_type_hint: "refresh_token" })).status).toBe(200);
    await refuses(renew(next));
  });
});

describe("blocking", () => {
  it("ends every sign-in and allows no other, until it's lifted", async () => {
    const { refresh_token, user } = await granted(exchange(await code()));
    const waiting = await code();
    const blocked = await admin("/admin/block", { account: user.id, reason: "phishing" });
    expect(await blocked.json()).toEqual({ account: user.id, login: "dana", github_id: dana.id, blocked: true });
    await refuses(renew(refresh_token));
    await refuses(exchange(waiting));
    dana.login = "dana-again";
    const page = await comesBack();
    expect(page.status).toBe(403);
    expect(await page.text()).toContain("dana-again can’t sign in here anymore");
    expect((await admin("/admin/unblock", { account: user.id })).status).toBe(200);
    await granted(exchange(await code()));
  });

  it("wins against sign-ins and renewals at the same moment", async () => {
    for (let round = 0; round < (isRealPostgres ? 20 : 3); round++) {
      dana.id = nextUser++;
      const { refresh_token, user } = await granted(exchange(await code()));
      const waiting = await code();
      const [renewed, , exchanged] = await Promise.all([renew(refresh_token), admin("/admin/block", { account: user.id, reason: "spam" }), exchange(waiting)]);
      for (const answer of [renewed, exchanged]) {
        if (answer!.status === 200) await refuses(renew(((await answer!.json()) as Tokens).refresh_token));
      }
    }
  });

  it("needs the admin's secret, an account and a reason", async () => {
    const { user } = await granted(exchange(await code()));
    expect((await admin("/admin/block", { account: user.id, reason: "spam" }, "b".repeat(40))).status).toBe(401);
    expect((await ask("/admin/block", { method: "POST" })).status).toBe(401);
    expect((await admin("/admin/block", { account: user.id })).status).toBe(400);
    expect((await admin("/admin/block", { account: "nobody", reason: "spam" })).status).toBe(404);
  });
});

describe("what's kept", () => {
  it("has no secret that anyone could sign in with", async () => {
    const tokens = await granted(exchange(await code()));
    const waiting = await code();
    const kept = JSON.stringify([await database.query("SELECT * FROM accounts"), await database.query("SELECT * FROM grants"), await database.query("SELECT * FROM codes")]);
    for (const secret of [waiting, tokens.refresh_token.split(".")[1]!, tokens.access_token, "gho_dana", "github-code"]) {
      expect(kept).not.toContain(secret);
      expect(kept).not.toContain(Buffer.from(secret).toString("hex"));
    }
  });

  it("keeps somebody the same while they use it, however long ago they signed in", async () => {
    const first = await granted(exchange(await code()));
    let { refresh_token } = first;
    for (let renewal = 0; renewal < 7; renewal++) {
      nowMs += 29 * DAY;
      ({ refresh_token } = await granted(renew(refresh_token)));
    }
    await post("/revoke", { token: refresh_token });
    await ask("/cron/cleanup", { headers: { Authorization: `Bearer ${config.cronSecret}` } });
    expect((await granted(exchange(await code()))).user.id).toBe(first.user.id);
  });

  it("goes once it's of no use, and a block stays", async () => {
    const { user } = await granted(exchange(await code()));
    dana.id = nextUser++;
    const blocked = await granted(exchange(await code()));
    await admin("/admin/block", { account: blocked.user.id, reason: "spam" });
    const cleanUp = (): Promise<Response> => ask("/cron/cleanup", { headers: { Authorization: `Bearer ${config.cronSecret}` } });
    const left = async (table: string, column = "account"): Promise<number> =>
      (await database.query(`SELECT 1 FROM ${table} WHERE ${column} = ANY($1)`, [[user.id, blocked.user.id]])).length;
    expect((await ask("/cron/cleanup")).status).toBe(401);
    nowMs += DAY;
    await cleanUp();
    expect([await left("codes"), await left("grants"), await left("accounts", "id")]).toEqual([0, 1, 2]);
    nowMs += 180 * DAY;
    await cleanUp();
    expect([await left("grants"), await left("accounts", "id")]).toEqual([0, 1]);
  });
});

describe("requests", () => {
  it("are refused when they're too big or for something else", async () => {
    expect((await post("/token", { grant_type: "refresh_token", client_id: "meh", refresh_token: "x".repeat(9000) })).status).toBe(413);
    await refuses(post("/token", { grant_type: "password", client_id: "meh" }), "unsupported_grant_type");
    await refuses(post("/token", { grant_type: "refresh_token", client_id: "other" }), "invalid_client");
    await refuses(post("/token", { grant_type: "refresh_token", client_id: "meh", refresh_token: "nonsense" }));
    expect((await ask("/token")).status).toBe(404);
  });

  it("answer that it's unavailable when the database is", async () => {
    const broken: Database = { query: () => Promise.reject(new Error("gone")), transaction: () => Promise.reject(new Error("gone")) };
    await expect(IdentityService.start({ config, database: broken, fetcher })).rejects.toThrow("gone");
    let isGone = false;
    const flaky: Database = { query: database.query, transaction: (run) => (isGone ? broken.transaction(run) : database.transaction(run)) };
    const its = await IdentityService.start({ config, database: flaky, fetcher, now: () => nowMs });
    isGone = true;
    const body = new URLSearchParams({ grant_type: "refresh_token", client_id: "meh", refresh_token: "a.b" });
    expect((await its.handle(new Request(`${ID}/token`, { method: "POST", body }))).status).toBe(503);
    const { cookie, gitHubUrl } = await opens();
    const answer = new URLSearchParams({ code: "github-code", state: gitHubUrl.searchParams.get("state")! });
    const back = await its.handle(new Request(`${ID}/callback?${answer}`, { headers: { Cookie: cookie } }));
    expect(back.status).toBe(503);
    expect(await back.text()).toContain("Sign-in isn’t working");
  });
});

describe("the database", () => {
  it("shortens the sign-ins that are there", async () => {
    const dropAll = () => database.query("DROP TABLE accounts, grants, codes, identity_schema_version CASCADE");
    await dropAll();
    await migrate(database, 1, "identity_schema_version", MIGRATIONS.slice(0, 1));
    await database.query("INSERT INTO accounts (id, github_id, login, created_at, last_used_at) VALUES ('old', 1, 'octocat', now(), now())");
    await database.query(`INSERT INTO grants (id, account, resource, secret, previous_secret, created_at, expires_at) VALUES
      ('long', 'old', 'x', 'a', 'b', now(), now() + interval '80 days'), ('short', 'old', 'x', 'a', NULL, now(), now() + interval '5 days')`);
    await migrate(database, 1, "identity_schema_version", MIGRATIONS);
    expect(
      await database.query(`SELECT id, round(extract(epoch FROM expires_at - now()) / 86400)::int AS days,
        round(extract(epoch FROM previous_expires_at - now()) / 86400)::int AS previous_days FROM grants ORDER BY id`),
    ).toEqual([
      { id: "long", days: 20, previous_days: 1 },
      { id: "short", days: -55, previous_days: null },
    ]);
    await dropAll();
  });

  it("keeps the rows from before versions, and gets each later migration once", async () => {
    const [first] = MIGRATIONS;
    const next = [first!, "ALTER TABLE accounts ADD COLUMN note text NOT NULL DEFAULT 'none'"];
    const dropAll = () => database.query("DROP TABLE accounts, grants, codes, identity_schema_version CASCADE");
    await dropAll();
    await migrate(database, 1, "identity_schema_version", [first!]);
    await database.query("DROP TABLE identity_schema_version");
    await database.query("INSERT INTO accounts (id, github_id, login, created_at, last_used_at) VALUES ('old', 1, 'octocat', now(), now())");

    await migrate(database, 1, "identity_schema_version", next);
    await migrate(database, 1, "identity_schema_version", next);
    await migrate(database, 1, "identity_schema_version", [first!]);

    expect(await database.query("SELECT login, note FROM accounts")).toEqual([{ login: "octocat", note: "none" }]);
    expect(await database.query("SELECT version FROM identity_schema_version")).toEqual([{ version: 2 }]);
    await dropAll();
  });
});
