import { gzipSync } from "node:zlib";
import { mkdtemp, readdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import {
  IDEMPOTENT_HEADER,
  TTL_MS,
  blobPathname,
  handleCleanup,
  handleDelete,
  handlePublish,
  handleUpdate,
  type ServiceConfig,
} from "../src/core.ts";
import { deriveIdempotentToken, isValidToken, verifyManageToken } from "../src/crypto.ts";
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
      const fetched = await store.get(blobPathname(token));
      expect(fetched).not.toBeNull();
      const del = await handleDelete(store, cfg, token, { authorization: `Bearer ${manage_token}` });
      expect(del.status).toBe(200);
      expect(await store.head(blobPathname(token))).toBeNull();
    } finally {
      await rm(dir, { recursive: true, force: true });
    }
  });

  it("mints random tokens when Idempotency-Key is absent or empty", async () => {
    const store = createMemoryBlobStore();
    const cfg = makeConfig();
    const payload = gz("<!doctype html><html><body>same</body></html>");

    const first = await handlePublish(store, cfg, payload, {});
    const second = await handlePublish(store, cfg, payload, { "Idempotency-Key": "" });
    expect(first.status).toBe(201);
    expect(second.status).toBe(201);
    expect(first.headers?.[IDEMPOTENT_HEADER]).toBeUndefined();
    expect(second.headers?.[IDEMPOTENT_HEADER]).toBeUndefined();
    const body1 = first.body as { token: string; idempotent?: boolean };
    const body2 = second.body as { token: string; idempotent?: boolean };
    expect(body1.idempotent).toBeUndefined();
    expect(body2.idempotent).toBeUndefined();
    expect(body1.token).not.toBe(body2.token);
    expect(store.size()).toBe(2);
  });

  it("handles idempotent publish retries, conflicts (different and same size), and manage_token", async () => {
    let now = 1_770_000_000_000;
    const store = createMemoryBlobStore(() => now);
    const cfg = makeConfig({ now: () => now });
    const key = "meh:artifact:pub-0123456789abcdef";
    const payloadA = gz("<!doctype html><html><body>alpha-1111</body></html>");
    const payloadSameSize = gz("<!doctype html><html><body>bravo-2222</body></html>");
    const payloadDiffSize = gz("<!doctype html><html><body>much longer payload content</body></html>");
    expect(payloadA.byteLength).toBe(payloadSameSize.byteLength);
    expect(payloadA.byteLength).not.toBe(payloadDiffSize.byteLength);

    const first = await handlePublish(store, cfg, payloadA, { "Idempotency-Key": key });
    expect(first.status).toBe(201);
    expect(first.headers?.[IDEMPOTENT_HEADER]).toBe("1");
    const b1 = first.body as {
      token: string;
      manage_token: string;
      url: string;
      expires_at_ms: number;
      idempotent: boolean;
    };
    expect(b1.token).toBe(deriveIdempotentToken(SECRET, key));
    expect(b1.token).toHaveLength(22);
    expect(isValidToken(b1.token)).toBe(true);
    expect(b1.idempotent).toBe(true);
    expect(b1.expires_at_ms).toBe(now + TTL_MS);
    expect(store.size()).toBe(1);

    now += 60_000;
    const retry = await handlePublish(store, cfg, payloadA, { "idempotency-key": key });
    expect(retry.status).toBe(200);
    expect(retry.headers?.[IDEMPOTENT_HEADER]).toBe("1");
    expect(retry.body).toEqual(first.body);
    expect(store.size()).toBe(1);

    const diffSize = await handlePublish(store, cfg, payloadDiffSize, { "Idempotency-Key": key });
    expect(diffSize.status).toBe(409);
    expect(diffSize.headers?.[IDEMPOTENT_HEADER]).toBe("1");
    expect(diffSize.body).toEqual({ error: "Idempotency key already used with different content" });

    const sameSize = await handlePublish(store, cfg, payloadSameSize, { "Idempotency-Key": key });
    expect(sameSize.status).toBe(409);
    expect(sameSize.headers?.[IDEMPOTENT_HEADER]).toBe("1");
    expect(sameSize.body).toEqual({ error: "Idempotency key already used with different content" });

    const upd = await handleUpdate(store, cfg, b1.token, payloadDiffSize, {
      authorization: `Bearer ${b1.manage_token}`,
    });
    expect(upd.status).toBe(200);

    const afterPut = await handlePublish(store, cfg, payloadA, { "Idempotency-Key": key });
    expect(afterPut.status).toBe(409);

    const del = await handleDelete(store, cfg, b1.token, {
      authorization: `Bearer ${b1.manage_token}`,
    });
    expect(del.status).toBe(200);
    expect(store.size()).toBe(0);
  });

  it("rejects malformed Idempotency-Key headers with 400", async () => {
    const store = createMemoryBlobStore();
    const cfg = makeConfig();
    const payload = gz("<html>ok</html>");

    const badKeys: Array<string | string[]> = [
      "too-short-15chr",
      "a".repeat(129),
      "   ",
      "has spaces inside 123456",
      "path/traversal/12345678",
      "header\ninjection-123456",
      "unicode-key-é-123456789",
      ["valid-key-0123456789", "valid-key-9876543210"],
    ];

    for (const bad of badKeys) {
      const res = await handlePublish(store, cfg, payload, { "Idempotency-Key": bad });
      expect(res.status, `key=${JSON.stringify(bad)}`).toBe(400);
    }

    const dupCasing = await handlePublish(store, cfg, payload, {
      "Idempotency-Key": "valid-key-0123456789",
      "idempotency-key": "valid-key-9876543210",
    });
    expect(dupCasing.status).toBe(400);

    const invalidKeyInvalidBody = await handlePublish(store, cfg, Buffer.from("not-gzip"), {
      "Idempotency-Key": "short",
    });
    expect(invalidKeyInvalidBody.status).toBe(400);
    expect((invalidKeyInvalidBody.body as { error: string }).error).toContain("Idempotency-Key");

    const minLen = await handlePublish(store, cfg, payload, {
      "Idempotency-Key": "a".repeat(16),
      "idempotency-key": undefined,
    });
    expect(minLen.status).toBe(201);
    expect(minLen.headers?.[IDEMPOTENT_HEADER]).toBe("1");

    const maxLen = await handlePublish(store, cfg, payload, {
      "Idempotency-Key": "b".repeat(128),
    });
    expect(maxLen.status).toBe(201);
    expect(maxLen.headers?.[IDEMPOTENT_HEADER]).toBe("1");
    expect(store.size()).toBe(2);
  });

  it("allows republishing an expired or deleted idempotent blob", async () => {
    let now = 1_800_000_000_000;
    const store = createMemoryBlobStore(() => now);
    const cfg = makeConfig({ now: () => now });
    const key = "republish-test-key-0123456789";
    const v1 = gz("<!doctype html><html>v1</html>");
    const v2 = gz("<!doctype html><html>v2-different</html>");
    const v3 = gz("<!doctype html><html>v3-after-delete</html>");

    const pub1 = await handlePublish(store, cfg, v1, { "Idempotency-Key": key });
    expect(pub1.status).toBe(201);
    const b1 = pub1.body as { token: string; manage_token: string; expires_at_ms: number };

    now += TTL_MS + 1000;
    const pub2 = await handlePublish(store, cfg, v2, { "Idempotency-Key": key });
    expect(pub2.status).toBe(201);
    expect(pub2.headers?.[IDEMPOTENT_HEADER]).toBe("1");
    const b2 = pub2.body as { token: string; manage_token: string; expires_at_ms: number };
    expect(b2.token).toBe(b1.token);
    expect(b2.expires_at_ms).toBe(now + TTL_MS);

    const retry2 = await handlePublish(store, cfg, v2, { "Idempotency-Key": key });
    expect(retry2.status).toBe(200);

    const del = await handleDelete(store, cfg, b2.token, {
      authorization: `Bearer ${b2.manage_token}`,
    });
    expect(del.status).toBe(200);
    expect(store.size()).toBe(0);

    now += 5_000;
    const pub3 = await handlePublish(store, cfg, v3, { "Idempotency-Key": key });
    expect(pub3.status).toBe(201);
    expect((pub3.body as { token: string }).token).toBe(b1.token);
    expect(store.size()).toBe(1);
  });

  it("preserves idempotency across SERVER_SECRET_PREV rotation", async () => {
    const now = 1_800_000_000_000;
    const store = createMemoryBlobStore(() => now);
    const oldCfg = makeConfig({ serverSecret: SECRET, now: () => now });
    const newSecret = "rotated-server-secret-fedcba9876543210";
    const rotatedCfg = makeConfig({ serverSecret: newSecret, serverSecretPrev: SECRET, now: () => now });
    const key = "rotation-idempotency-key-123456";
    const payload = gz("<!doctype html><html>rotated</html>");

    const first = await handlePublish(store, oldCfg, payload, { "Idempotency-Key": key });
    expect(first.status).toBe(201);
    const b1 = first.body as { token: string; url: string };

    const retry = await handlePublish(store, rotatedCfg, payload, { "Idempotency-Key": key });
    expect(retry.status).toBe(200);
    const b2 = retry.body as { token: string; manage_token: string; url: string };
    expect(b2.token).toBe(b1.token);
    expect(b2.url).toBe(b1.url);
    expect(verifyManageToken([newSecret, SECRET], b2.token, b2.manage_token)).toBe(true);
    expect(store.size()).toBe(1);

    const conflict = await handlePublish(store, rotatedCfg, gz("<!doctype html><html>other</html>"), {
      "Idempotency-Key": key,
    });
    expect(conflict.status).toBe(409);
  });

  it("supports idempotency, atomic races, expiry, and cleanup on local fs store", async () => {
    const dir = await mkdtemp(join(tmpdir(), "meh-pub-idem-"));
    try {
      let now = Date.now();
      const store = createFsBlobStore(dir);
      const cfg = makeConfig({ now: () => now });
      const key = "fs-idempotency-key-0123456789abcd";
      const p1 = gz("<!doctype html><html><body>fs-alpha-111</body></html>");
      const p1SameSize = gz("<!doctype html><html><body>fs-bravo-222</body></html>");
      expect(p1.byteLength).toBe(p1SameSize.byteLength);

      const [r1, r2] = await Promise.all([
        handlePublish(store, cfg, p1, { "Idempotency-Key": key }),
        handlePublish(store, cfg, p1, { "Idempotency-Key": key }),
      ]);
      expect([r1.status, r2.status].sort()).toEqual([200, 201]);
      expect(r1.body).toEqual(r2.body);
      expect(r1.headers?.[IDEMPOTENT_HEADER]).toBe("1");
      expect(r2.headers?.[IDEMPOTENT_HEADER]).toBe("1");

      const entries = await readdir(join(dir, "v1"));
      expect(entries).toHaveLength(1);
      expect(entries[0]?.endsWith(".bin")).toBe(true);

      const conflict = await handlePublish(store, cfg, p1SameSize, { "Idempotency-Key": key });
      expect(conflict.status).toBe(409);

      now += TTL_MS + 60_000;
      const republished = await handlePublish(store, cfg, p1SameSize, { "Idempotency-Key": key });
      expect(republished.status).toBe(201);
      const { token, manage_token } = republished.body as { token: string; manage_token: string };

      const del = await handleDelete(store, cfg, token, { authorization: `Bearer ${manage_token}` });
      expect(del.status).toBe(200);
      expect(await readdir(join(dir, "v1"))).toHaveLength(0);

      const toClean = await handlePublish(store, cfg, p1, { "Idempotency-Key": "fs-cleanup-key-0123456789" });
      expect(toClean.status).toBe(201);
      const cleaned = await handleCleanup(
        store,
        makeConfig({ now: () => Date.now() + TTL_MS + 60_000 }),
        { authorization: `Bearer ${CRON}` },
      );
      expect(cleaned.status).toBe(200);
      expect(cleaned.body).toEqual({ scanned: 1, deleted: 1, unfinished: false });
      expect(await readdir(join(dir, "v1"))).toHaveLength(0);
    } finally {
      await rm(dir, { recursive: true, force: true });
    }
  });
});
