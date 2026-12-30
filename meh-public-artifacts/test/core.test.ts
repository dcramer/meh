import { gzipSync } from "node:zlib";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import {
  TTL_MS,
  blobPathname,
  handleCleanup,
  handleDelete,
  handlePublish,
  handleUpdate,
  type ServiceConfig,
} from "../src/core.ts";
import { createFsBlobStore } from "../src/stores/fs.ts";
import { createMemoryBlobStore } from "../src/stores/memory.ts";

const SECRET = "test-server-secret-0123456789abcdef";
const CRON = "test-cron-secret-0123456789abcdef";

function gz(html: string): Uint8Array {
  return new Uint8Array(gzipSync(Buffer.from(html, "utf8")));
}

function makeConfig(overrides: Partial<ServiceConfig> = {}): ServiceConfig {
  return {
    publicUrl: "https://mehusercontent.com",
    serverSecret: SECRET,
    cronSecret: CRON,
    closed: false,
    ...overrides,
  };
}

describe("meh-public-artifacts core", () => {
  it("publishes, updates with HMAC manage_token, and deletes cleanly", async () => {
    let now = 1_770_000_000_000;
    const store = createMemoryBlobStore(() => now);
    const cfg = makeConfig({ now: () => now });

    const pub = await handlePublish(store, cfg, gz("<!doctype html><html><body>v1</body></html>"), {});
    expect(pub.status).toBe(201);
    const body = pub.body as { token: string; manage_token: string; url: string; expires_at_ms: number };
    expect(body.url).toBe(`https://mehusercontent.com/s/${body.token}`);
    expect(body.manage_token.startsWith("v1.")).toBe(true);
    expect(body.expires_at_ms).toBe(now + TTL_MS);
    expect(store.size()).toBe(1);

    const badUpdate = await handleUpdate(store, cfg, body.token, gz("<!doctype html><html>v2</html>"), {
      authorization: "Bearer v1.wrong",
    });
    expect(badUpdate.status).toBe(403);

    now += 5 * 24 * 60 * 60 * 1000;
    const upd = await handleUpdate(store, cfg, body.token, gz("<!doctype html><html><body>v2</body></html>"), {
      authorization: `Bearer ${body.manage_token}`,
    });
    expect(upd.status).toBe(200);
    expect((upd.body as { expires_at_ms: number }).expires_at_ms).toBe(now + TTL_MS);

    const del = await handleDelete(store, cfg, body.token, {
      authorization: `Bearer ${body.manage_token}`,
    });
    expect(del.status).toBe(200);
    expect(store.size()).toBe(0);

    const resurrect = await handleUpdate(store, cfg, body.token, gz("<!doctype html><html>v3</html>"), {
      authorization: `Bearer ${body.manage_token}`,
    });
    expect(resurrect.status).toBe(404);
  });

  it("rejects non-gzip, non-HTML, oversized gzip bombs, and respects CLOSED=1", async () => {
    const store = createMemoryBlobStore();
    const cfg = makeConfig();

    const plain = await handlePublish(store, cfg, Buffer.from("<html>hi</html>"), {});
    expect(plain.status).toBe(400);

    const notHtml = await handlePublish(store, cfg, gz('{"not":"html"}'), {});
    expect(notHtml.status).toBe(400);

    const bombHtml = `<!doctype html><html><body>${"a".repeat(9 * 1024 * 1024)}</body></html>`;
    const bomb = await handlePublish(store, cfg, gz(bombHtml), {});
    expect(bomb.status).toBe(413);

    const closed = await handlePublish(store, makeConfig({ closed: true }), gz("<html>ok</html>"), {});
    expect(closed.status).toBe(503);
  });

  it("rejects updates to expired blobs even before cron cleanup runs", async () => {
    let now = 1_800_000_000_000;
    const store = createMemoryBlobStore(() => now);
    const cfg = makeConfig({ now: () => now });

    const pub = await handlePublish(store, cfg, gz("<!doctype html><html>v1</html>"), {});
    const { token, manage_token } = pub.body as { token: string; manage_token: string };

    now += TTL_MS + 1000;
    const expiredUpdate = await handleUpdate(store, cfg, token, gz("<!doctype html><html>v2</html>"), {
      authorization: `Bearer ${manage_token}`,
    });
    expect(expiredUpdate.status).toBe(404);
  });

  it("cleans up blobs older than 30 days and guards missing CRON_SECRET", async () => {
    const now = 1_800_000_000_000;
    const store = createMemoryBlobStore(() => now);
    const cfg = makeConfig({ now: () => now });

    const a = (await handlePublish(store, cfg, gz("<html>old</html>"), {})).body as { token: string };
    const b = (await handlePublish(store, cfg, gz("<html>fresh</html>"), {})).body as { token: string };
    store.setUploadedAt(blobPathname(a.token), new Date(now - TTL_MS - 1000));

    const noSecret = await handleCleanup(store, makeConfig({ cronSecret: undefined }), {
      authorization: "Bearer undefined",
    });
    expect(noSecret.status).toBe(500);

    const badAuth = await handleCleanup(store, cfg, { authorization: "Bearer nope" });
    expect(badAuth.status).toBe(401);

    const ok = await handleCleanup(store, cfg, { authorization: `Bearer ${CRON}` });
    expect(ok.status).toBe(200);
    expect(ok.body).toEqual({ scanned: 2, deleted: 1, unfinished: false });
    expect(await store.head(blobPathname(a.token))).toBeNull();
    expect(await store.head(blobPathname(b.token))).not.toBeNull();
  });

  it("works with the local filesystem store for self-hosting", async () => {
    const dir = await mkdtemp(join(tmpdir(), "meh-pub-"));
    try {
      const store = createFsBlobStore(dir);
      const cfg = makeConfig();
      const pub = await handlePublish(store, cfg, gz("<html>fs</html>"), {});
      expect(pub.status).toBe(201);
      const { token, manage_token } = pub.body as { token: string; manage_token: string };
      const fetched = await store.get!(blobPathname(token));
      expect(fetched).not.toBeNull();
      const del = await handleDelete(store, cfg, token, { authorization: `Bearer ${manage_token}` });
      expect(del.status).toBe(200);
      expect(await store.head(blobPathname(token))).toBeNull();
    } finally {
      await rm(dir, { recursive: true, force: true });
    }
  });
});
