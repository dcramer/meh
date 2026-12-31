import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { gzipSync } from "node:zlib";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import type { ServiceConfig } from "../src/core.ts";
import { MAIN_SITE_URL, createNodeHandler } from "../src/node_server.ts";
import { createFsBlobStore } from "../src/stores/fs.ts";

const PACKAGE_ROOT = join(import.meta.dirname, "..");
const PUBLIC_DIR = join(PACKAGE_ROOT, "public");

describe("meh-public-artifacts HTTP routing", () => {
  let server: Server;
  let baseUrl: string;
  let dataDir: string;

  beforeAll(async () => {
    dataDir = await mkdtemp(join(tmpdir(), "meh-pub-srv-"));
    const store = createFsBlobStore(dataDir);
    const config: ServiceConfig = {
      publicUrl: "https://mehusercontent.com",
      serverSecret: "test-server-secret-0123456789abcdef",
      cronSecret: "test-cron-secret-0123456789abcdef",
      closed: false,
    };
    server = createServer(createNodeHandler(store, config, PUBLIC_DIR));
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const addr = server.address() as AddressInfo;
    baseUrl = `http://127.0.0.1:${addr.port}`;
  });

  afterAll(async () => {
    await new Promise<void>((resolve, reject) => server.close((err) => (err ? reject(err) : resolve())));
    await rm(dataDir, { recursive: true, force: true });
  });

  it("redirects GET and HEAD on / and /index.html to the main Meh website", async () => {
    for (const path of ["/", "/index.html"]) {
      for (const method of ["GET", "HEAD"] as const) {
        const res = await fetch(`${baseUrl}${path}`, { method, redirect: "manual" });
        expect(res.status, `${method} ${path}`).toBe(302);
        expect(res.headers.get("location"), `${method} ${path}`).toBe(MAIN_SITE_URL);
        expect(res.headers.get("x-robots-tag")).toBe("noindex, nofollow, noarchive");
        expect(await res.text()).toBe("");
      }
    }
  });

  it("keeps /config.json, /sandbox.html, and /s/:token working", async () => {
    const configRes = await fetch(`${baseUrl}/config.json`, { redirect: "manual" });
    expect(configRes.status).toBe(200);
    expect(await configRes.json()).toEqual({ blobBase: "/b", sandboxOrigin: "" });

    const sandboxRes = await fetch(`${baseUrl}/sandbox.html`, { redirect: "manual" });
    expect(sandboxRes.status).toBe(200);
    expect(sandboxRes.headers.get("content-security-policy")).toContain("sandbox allow-scripts allow-forms");
    expect(sandboxRes.headers.get("x-dns-prefetch-control")).toBe("off");

    const viewerRes = await fetch(`${baseUrl}/s/abcdefghijklmnopqrstuv`, { redirect: "manual" });
    expect(viewerRes.status).toBe(200);
    expect(viewerRes.headers.get("content-security-policy")).toContain("frame-ancestors 'none'");
    expect(await viewerRes.text()).toContain("Shared Artifact");
  });

  it("configures matching homepage redirects in vercel.json without affecting other routes", async () => {
    const raw = await readFile(join(PACKAGE_ROOT, "vercel.json"), "utf8");
    const vercel = JSON.parse(raw) as {
      redirects?: Array<{ source: string; destination: string; statusCode?: number }>;
      rewrites?: Array<{ source: string; destination: string }>;
      headers?: Array<{ source: string }>;
    };

    expect(vercel.redirects).toEqual([
      { source: "/", destination: MAIN_SITE_URL, statusCode: 302 },
      { source: "/index.html", destination: MAIN_SITE_URL, statusCode: 302 },
    ]);
    expect(vercel.rewrites).toContainEqual({ source: "/s/:token", destination: "/viewer.html" });
    expect(vercel.rewrites).toContainEqual({ source: "/b/:token", destination: "/api/b/:token" });
    expect(vercel.headers?.some((h) => h.source === "/sandbox\\.html")).toBe(true);
  });

  it("handles Idempotency-Key over HTTP on POST /api/publish (201 -> 200 -> 409 -> 400 -> DELETE -> 201)", async () => {
    const body1 = gzipSync(Buffer.from("<!doctype html><html><body>http-v1</body></html>", "utf8"));
    const body2 = gzipSync(Buffer.from("<!doctype html><html><body>http-v2-different</body></html>", "utf8"));
    const key = "http-idempotency-key-0123456789";

    const bad = await fetch(`${baseUrl}/api/publish`, {
      method: "POST",
      headers: { "Idempotency-Key": "short" },
      body: body1,
    });
    expect(bad.status).toBe(400);

    const first = await fetch(`${baseUrl}/api/publish`, {
      method: "POST",
      headers: { "Idempotency-Key": key },
      body: body1,
    });
    expect(first.status).toBe(201);
    expect(first.headers.get("x-meh-idempotent")).toBe("1");
    const j1 = (await first.json()) as {
      token: string;
      url: string;
      manage_token: string;
      expires_at_ms: number;
      idempotent: boolean;
    };
    expect(j1.idempotent).toBe(true);

    const second = await fetch(`${baseUrl}/api/publish`, {
      method: "POST",
      headers: { "Idempotency-Key": key },
      body: body1,
    });
    expect(second.status).toBe(200);
    expect(second.headers.get("x-meh-idempotent")).toBe("1");
    const j2 = await second.json();
    expect(j2).toEqual(j1);

    const conflict = await fetch(`${baseUrl}/api/publish`, {
      method: "POST",
      headers: { "Idempotency-Key": key },
      body: body2,
    });
    expect(conflict.status).toBe(409);
    expect(conflict.headers.get("x-meh-idempotent")).toBe("1");
    expect(await conflict.json()).toEqual({ error: "Idempotency key already used with different content" });

    const blobRes = await fetch(`${baseUrl}/b/${j1.token}.bin`);
    expect(blobRes.status).toBe(200);
    expect(Buffer.from(await blobRes.arrayBuffer())).toEqual(body1);

    const del = await fetch(`${baseUrl}/api/publish/${j1.token}`, {
      method: "DELETE",
      headers: { Authorization: `Bearer ${j1.manage_token}` },
    });
    expect(del.status).toBe(200);
    expect(await del.json()).toEqual({ deleted: true });

    const third = await fetch(`${baseUrl}/api/publish`, {
      method: "POST",
      headers: { "Idempotency-Key": key },
      body: body2,
    });
    expect(third.status).toBe(201);
    expect(third.headers.get("x-meh-idempotent")).toBe("1");
    const j3 = (await third.json()) as { token: string; manage_token: string };
    expect(j3.token).toBe(j1.token);

    await fetch(`${baseUrl}/api/publish/${j3.token}`, {
      method: "DELETE",
      headers: { Authorization: `Bearer ${j3.manage_token}` },
    });
  });
});
