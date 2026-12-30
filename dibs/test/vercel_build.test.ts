import { PGLiteSocketServer } from "@electric-sql/pglite-socket";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { resolve } from "node:path";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { openEmptyPostgres } from "./empty_postgres.ts";
import { PRIVATE_KEY } from "./fake_github.ts";
import { freePort } from "./harness.ts";

let database: Awaited<ReturnType<typeof openEmptyPostgres>>;
beforeAll(async () => {
  database = await openEmptyPostgres();
});
afterAll(async () => {
  await database?.close();
});

const OUT = ".vercel/output";
const read = (file: string) => JSON.parse(readFileSync(`${OUT}/${file}`, "utf8"));

it("gives Vercel one function for every address that isn't a file, and the files with their headers", () => {
  const { routes, crons } = read("config.json");
  const [files, filesystem, rest] = routes;
  const isFile = new RegExp(`^${files.src}$`);
  const names = readdirSync("public").filter((name) => name !== "_headers");
  expect(names.filter((name) => !isFile.test(`/${name}`) || !existsSync(`${OUT}/static/${name}`))).toEqual([]);
  expect(existsSync(`${OUT}/static/_headers`)).toBe(false);
  expect(isFile.test("/acme/rocket.js")).toBe(false);
  expect(files.headers).toMatchObject({ "X-Content-Type-Options": "nosniff" });
  expect([filesystem, rest]).toEqual([{ handle: "filesystem" }, { src: "/.*", dest: "/index" }]);
  expect(crons).toEqual([{ path: "/cleanup", schedule: "0 4 * * *" }]);
});

it("lets a function run longer than an agent may wait for an answer", () => {
  const { runtime, handler, maxDuration } = read("functions/index.func/.vc-config.json");
  expect(runtime).toBe(`nodejs${readFileSync("../.node-version", "utf8").split(".")[0]}.x`);
  expect(existsSync(`${OUT}/functions/index.func/${handler}`)).toBe(true);
  const [, wait] = /WAIT_MS = ([\d_]+)/.exec(readFileSync("src/tools.ts", "utf8"))!;
  expect(maxDuration * 1000).toBeGreaterThan(Number(wait!.replaceAll("_", "")) + 20_000);
});

it("runs what it gives Vercel, on a Postgres database it connects to", async () => {
  const [port, databasePort] = [await freePort(), await freePort()];
  const socket = new PGLiteSocketServer({ db: database, port: databasePort, host: "127.0.0.1", maxConnections: 5 });
  await socket.start();
  const url = `http://localhost:${port}`;
  const settings = { PUBLIC_URL: url, GITHUB_CLIENT_ID: "a", GITHUB_CLIENT_SECRET: "b", GITHUB_PRIVATE_KEY: PRIVATE_KEY, GITHUB_APP_SLUG: "c", CRON_SECRET: "long secret", DATABASE_URL: `postgres://postgres:postgres@127.0.0.1:${databasePort}/postgres` };
  for (const [name, value] of Object.entries(settings)) vi.stubEnv(name, value);
  const { default: listen } = await import(resolve(`${OUT}/functions/index.func/index.mjs`));
  const http = createServer(listen).listen(port);
  try {
    const status = async (path: string, init?: RequestInit) => (await fetch(url + path, init)).status;
    expect(await (await fetch(url)).text()).toContain("Sign in with GitHub");
    expect(await Promise.all([status("/acme/rocket"), status("/.well-known/oauth-authorization-server"), status("/mcp", { method: "POST" }), status("/cleanup")])).toEqual([200, 200, 401, 401]);
    const app = { redirect_uris: ["http://127.0.0.1:3456/callback"], token_endpoint_auth_method: "none" };
    expect(await status("/register", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(app) })).toBe(201);
    expect(await status("/cleanup", { headers: { Authorization: "Bearer long secret" } })).toBe(204);
    expect((await database.query("SELECT key FROM dibs_key_values WHERE key LIKE 'client:%'")).rows).toHaveLength(1);
  } finally {
    vi.unstubAllEnvs();
    http.closeAllConnections();
    http.close();
    await socket.stop();
  }
});
