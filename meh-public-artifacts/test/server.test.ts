import { readFile } from "node:fs/promises";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import type { ServiceConfig } from "../src/core.ts";
import { MAIN_SITE_URL, createNodeHandler } from "../src/node_server.ts";
import { createMemoryBlobStore } from "../src/stores/memory.ts";

const PACKAGE_ROOT = join(import.meta.dirname, "..");
const PUBLIC_DIR = join(PACKAGE_ROOT, "public");

describe("meh-public-artifacts HTTP routing", () => {
  let server: Server;
  let baseUrl: string;

  beforeAll(async () => {
    const store = createMemoryBlobStore();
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
});
