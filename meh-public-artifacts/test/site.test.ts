import { mkdtemp, rm } from "node:fs/promises";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, expect, it } from "vitest";
import { configFromEnv } from "../src/config.ts";
import { siteServer } from "../src/node_server.ts";
import { pgliteDatabase } from "../src/pglite_database.ts";
import { PublishingService } from "../src/service.ts";
import { MemoryStore } from "./memory_store.ts";

const ENV = {
  PUBLIC_URL: "https://artifacts.example.com",
  ALLOWED_GITHUB_IDS: "1, 22",
  ADMIN_SECRET: "admin-secret-0123456789abcdef0123456789",
  CRON_SECRET: "cron-secret-0123456789abcdef01234567890",
};

const folder = await mkdtemp(join(tmpdir(), "meh-public-artifacts-site-"));
const database = await pgliteDatabase(join(folder, "not-there-yet/database"));
const service = await PublishingService.start({ config: configFromEnv(ENV), database, store: new MemoryStore(Date.now) });
const server = await siteServer({ service, takesReports: true });
await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
afterAll(async () => {
  server.close();
  await database.close();
  await rm(folder, { recursive: true });
});

it("serves a shared page's frame with the headers that isolate it", async () => {
  const viewer = await fetch(`${url}/s/abcdefghijklmnopqrstuv`);
  expect(viewer.status).toBe(200);
  expect(viewer.headers.get("Content-Security-Policy")).toMatch(/^default-src 'none'; script-src 'self';[^,]*connect-src 'self';[^,]*$/);
  expect(viewer.headers.get("X-Robots-Tag")).toContain("noindex");
  const sandbox = await fetch(`${url}/sandbox.html`);
  expect(sandbox.headers.get("Content-Security-Policy")).toMatch(/^sandbox allow-scripts allow-forms; default-src 'none'[^,]*$/);
  expect(sandbox.headers.get("Connection-Allowlist")).toBe("()");
  for (const other of ["/sandbox%2Ehtml", "/viewer%2Ehtml", "/viewer.js"]) {
    expect((await fetch(`${url}${other}`)).headers.get("Content-Security-Policy")).toBe("default-src 'none'; sandbox; frame-ancestors 'none'");
  }
  expect(await (await fetch(`${url}/config.json`)).json()).toEqual({ sandboxOrigin: "", takesReports: true });
});

it("hands everything else to the service, and keeps files to itself", async () => {
  expect((await fetch(url, { redirect: "manual" })).headers.get("Location")).toBe("https://meh.tools/");
  expect((await fetch(`${url}/b/abcdefghijklmnopqrstuv.bin`)).status).toBe(404);
  const published = await fetch(`${url}/api/publish`, { method: "POST", body: "x" });
  expect(published.status).toBe(401);
  expect(await published.json()).toMatchObject({ code: "sign_in_needed" });
  expect((await fetch(`${url}/vercel.json`)).status).toBe(404);
});

it.each([
  ["an address with a path", { PUBLIC_URL: "https://artifacts.example.com/" }],
  ["no list of who may publish", { ALLOWED_GITHUB_IDS: "" }],
  ["names instead of numbers", { ALLOWED_GITHUB_IDS: "dana" }],
  ["a short secret", { ADMIN_SECRET: "short" }],
  ["a DSN without a key", { SENTRY_DSN: "https://o1.ingest.us.sentry.io/2" }],
])("doesn't start with %s", (_, changes) => {
  expect(() => configFromEnv({ ...ENV, ...changes })).toThrow();
});

it("takes a list, or everyone only when that's said", () => {
  expect(configFromEnv(ENV).allowedGitHubIds).toEqual(new Set([1, 22]));
  expect(configFromEnv({ ...ENV, ALLOWED_GITHUB_IDS: "*" }).allowedGitHubIds).toBe("everyone");
});
