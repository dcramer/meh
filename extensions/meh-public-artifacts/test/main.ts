import { assert, cache, render, test } from "meh/test";

const FUTURE = Date.now() + 20 * 24 * 60 * 60 * 1000;

test("unpublished artifact shows publish button and live-API warning", async () => {
  const view = await render.artifact({
    artifact: {
      name: "Fleet View",
      version: 2,
      files: {
        "index.html": "<html><body><script>meh.devices()</script></body></html>",
      },
      state: { items: [1, 2, 3] },
    },
  });
  assert.match(view.text, /Make public/);
  assert.match(view.text, /meh\.devices/);
  assert.match(view.text, /Include current data/);
});

test("publish action uploads gzipped bundle, saves record, and copies link", async () => {
  const view = await render.artifact({
    artifact: {
      name: "Chart",
      version: 1,
      files: { "index.html": "<!doctype html><html><body>hi</body></html>" },
      state: { count: 7 },
      responses: {
        "POST https://mehusercontent.com/api/publish": {
          status: 201,
          json: {
            token: "abc123def456ghi789jkl01",
            url: "https://mehusercontent.com/s/abc123def456ghi789jkl01",
            expires_at_ms: FUTURE,
          },
        },
      },
    },
  });

  const after = await view.click("Make public");
  assert.equal(after.effects.http?.length, 1);
  assert.equal(after.effects.http?.[0]?.method, "POST");
  assert.equal(after.effects.http?.[0]?.compress, "gzip");
  assert.deepEqual(after.effects.copied, ["https://mehusercontent.com/s/abc123def456ghi789jkl01"]);
  assert.match(after.text, /Public · v1/);
  assert.match(after.text, /https:\/\/mehusercontent\.com\/s\/abc123def456ghi789jkl01 \[Copy\] \[Open\]/);
});

test("glance flags outdated version and update action puts in place", async () => {
  const saved = {
    host: "mehusercontent.com",
    token: "abc123def456ghi789jkl01",
    url: "https://mehusercontent.com/s/abc123def456ghi789jkl01",
    published_version: 1,
    published_state_rev: 0,
    included_state: true,
    published_at_ms: Date.now() - 1000,
    expires_at_ms: FUTURE,
  };

  const glance = await render.glance({
    artifact: { version: 2, saved },
  });
  assert.deepEqual(glance, { says: "Public · outdated", tone: "warn" });

  const view = await render.artifact({
    artifact: {
      version: 2,
      saved,
      files: { "index.html": "<!doctype html><html><body>v2</body></html>" },
      responses: {
        "PUT https://mehusercontent.com/api/publish/abc123def456ghi789jkl01": {
          status: 200,
          json: { url: saved.url, expires_at_ms: FUTURE + 1000 },
        },
      },
    },
  });
  assert.match(view.text, /Outdated · v1/);
  assert.match(view.text, /v2 ready · live copy is v1/);
  assert.match(view.text, /\[Update\]/);

  const after = await view.click("Update");
  assert.equal(after.effects.http?.[0]?.method, "PUT");
  assert.equal(after.effects.http?.[0]?.headers?.["X-Manage-Token"], undefined);
  assert.match(after.text, /Public · v2/);

  const dataChanged = await render.artifact({
    artifact: { version: 1, state_rev: 1, saved },
  });
  assert.match(dataChanged.text, /Saved data changed · live copy is v1/);
  assert.match(dataChanged.text, /\[Update\]/);
});

test("unpublish deletes remote blob and clears saved record", async () => {
  const saved = {
    host: "mehusercontent.com",
    token: "abc123def456ghi789jkl01",
    url: "https://mehusercontent.com/s/abc123def456ghi789jkl01",
    published_version: 1,
    published_state_rev: 0,
    included_state: true,
    published_at_ms: Date.now() - 1000,
    expires_at_ms: FUTURE,
  };

  const view = await render.artifact({
    artifact: {
      version: 1,
      saved,
      responses: {
        "DELETE https://mehusercontent.com/api/publish/abc123def456ghi789jkl01": {
          status: 200,
          json: { deleted: true },
        },
      },
    },
  });

  const after = await view.click("Unpublish");
  assert.equal(after.effects.http?.[0]?.method, "DELETE");
  assert.match(after.text, /Make public/);
});

const PUBLISHED = {
  host: "mehusercontent.com",
  token: "abc123def456ghi789jkl01",
  url: "https://mehusercontent.com/s/abc123def456ghi789jkl01",
  published_version: 1,
  published_state_rev: 0,
  included_state: true,
  published_at_ms: Date.now() - 1000,
  expires_at_ms: FUTURE,
};

test("a new link replaces the old one, which goes once the new one is there", async () => {
  const view = await render.artifact({
    artifact: {
      version: 1,
      saved: PUBLISHED,
      files: { "index.html": "<!doctype html><html><body>hi</body></html>" },
      responses: {
        "DELETE https://mehusercontent.com/api/publish/abc123def456ghi789jkl01": {
          status: 200,
          json: { deleted: true },
        },
        "POST https://mehusercontent.com/api/publish": {
          status: 201,
          json: {
            token: "new123def456ghi789jkl02",
            url: "https://mehusercontent.com/s/new123def456ghi789jkl02",
            expires_at_ms: FUTURE,
          },
        },
      },
    },
  });
  const after = await view.click("New link");
  assert.deepEqual(after.effects.http?.map((its) => its.method), ["POST", "DELETE"]);
  assert.deepEqual(after.effects.copied, ["https://mehusercontent.com/s/new123def456ghi789jkl02"]);
});

test("an old link that can't be taken down stays, and the new one goes", async () => {
  const view = await render.artifact({
    artifact: {
      version: 1,
      saved: PUBLISHED,
      files: { "index.html": "<!doctype html><html><body>hi</body></html>" },
      responses: {
        "POST https://mehusercontent.com/api/publish": {
          status: 201,
          json: {
            token: "new123def456ghi789jkl02",
            url: "https://mehusercontent.com/s/new123def456ghi789jkl02",
            expires_at_ms: FUTURE,
          },
        },
        "DELETE https://mehusercontent.com/api/publish/abc123def456ghi789jkl01": {
          status: 500,
          json: { error: "try again" },
        },
        "DELETE https://mehusercontent.com/api/publish/new123def456ghi789jkl02": {
          status: 200,
          json: { deleted: true },
        },
      },
    },
  });
  await assert.rejects(view.click("New link"), /try again/);
});

test("status tool reports unpublished and published artifacts without HTTP calls", async () => {
  const unpublished = await render.tool({
    tool: "status",
    artifact: { name: "Metrics", version: 2 },
  });
  assert.equal(unpublished.effects.http?.length ?? 0, 0);
  assert.match((unpublished.result as { text: string }).text, /not currently published/);

  const saved = {
    host: "mehusercontent.com",
    token: "abc123def456ghi789jkl01",
    url: "https://mehusercontent.com/s/abc123def456ghi789jkl01",
    published_version: 1,
    published_state_rev: 0,
    included_state: false,
    published_at_ms: Date.now() - 1000,
    expires_at_ms: FUTURE,
  };
  const published = await render.tool({
    tool: "status",
    artifact: { name: "Metrics", version: 2, saved },
  });
  assert.equal(published.effects.http?.length ?? 0, 0);
  assert.match((published.result as { text: string }).text, /outdated/);
});

test("publish tool requires explicit include_state when saved state is non-empty", async () => {
  await assert.rejects(
    () =>
      render.tool({
        tool: "publish",
        mode: "describe",
        args: {},
        artifact: {
          name: "Checklist",
          version: 1,
          state: { items: ["a"] },
        },
      }),
    /include_state/,
  );

  const ok = await render.tool({
    tool: "publish",
    mode: "describe",
    args: { include_state: true },
    artifact: {
      name: "Checklist",
      version: 1,
      state: { items: ["a"] },
    },
  });
  const asked = ok.result as { title: string; caution: string; include_state: boolean };
  assert.equal(asked.include_state, true);
  assert.equal(asked.title, "Make {name} public");
  assert.match(asked.caution, /files and saved state/);
});

test("publish tool sends Idempotency-Key and saves its link", async () => {
  const ran = await render.tool({
    tool: "publish",
    args: { include_state: false },
    idempotency_key: "secret-idem-key-001",
    artifact: {
      name: "Board",
      version: 3,
      files: { "index.html": "<!doctype html><html><body>v3</body></html>" },
      responses: {
        "POST https://mehusercontent.com/api/publish": {
          status: 201,
          headers: { "x-meh-idempotent": "1" },
          json: {
            token: "tok12345678901234567890",
            url: "https://mehusercontent.com/s/tok12345678901234567890",
            expires_at_ms: FUTURE,
          },
        },
      },
    },
  });

  assert.equal(ran.effects.http?.length, 1);
  assert.equal(ran.effects.http?.[0]?.method, "POST");
  assert.equal(ran.effects.http?.[0]?.headers?.["Idempotency-Key"], "secret-idem-key-001");
  assert.match(
    (ran.result as { text: string }).text,
    /Published "Board" v3 to https:\/\/mehusercontent\.com\/s\/tok12345678901234567890 \(expires /,
  );
  assert.equal((ran.saved as { token?: string })?.token, "tok12345678901234567890");
});

test("publish tool updates its link in place, and publishes a new one if that link is gone", async () => {
  const saved = {
    host: "mehusercontent.com",
    token: "tok12345678901234567890",
    url: "https://mehusercontent.com/s/tok12345678901234567890",
    published_version: 2,
    published_state_rev: 0,
    included_state: false,
    published_at_ms: Date.now() - 1000,
    expires_at_ms: FUTURE,
  };

  const updated = await render.tool({
    tool: "publish",
    args: { include_state: false },
    idempotency_key: "secret-idem-key-002",
    artifact: {
      name: "Board",
      version: 3,
      saved,
      files: { "index.html": "<!doctype html><html><body>v3</body></html>" },
      responses: {
        "PUT https://mehusercontent.com/api/publish/tok12345678901234567890": {
          status: 200,
          json: { url: saved.url, expires_at_ms: FUTURE + 1000 },
        },
      },
    },
  });
  assert.equal(updated.effects.http?.[0]?.method, "PUT");
  assert.match((updated.result as { text: string }).text, /Updated public link for "Board" to v3/);

  const asked = await render.tool({
    tool: "publish",
    mode: "describe",
    args: { include_state: false },
    artifact: { name: "Board", version: 3, saved },
  });
  const { title, facts } = asked.result as { title: string; facts: { words: string }[] };
  assert.equal(title, "Update public link for {name}");
  assert.equal(facts[0]?.words, "mehusercontent.com/s/tok12345678901234567890");

  const replaced = await render.tool({
    tool: "publish",
    args: { include_state: false },
    artifact: {
      name: "Board",
      version: 3,
      saved,
      files: { "index.html": "<!doctype html><html><body>v3</body></html>" },
      responses: {
        "PUT https://mehusercontent.com/api/publish/tok12345678901234567890": {
          status: 404,
          json: { error: "Not found" },
        },
        "POST https://mehusercontent.com/api/publish": {
          status: 201,
          json: {
            token: "new12345678901234567890",
            url: "https://mehusercontent.com/s/new12345678901234567890",
            expires_at_ms: FUTURE,
          },
        },
      },
    },
  });
  assert.match((replaced.result as { text: string }).text, /Published "Board" v3 to .*new12345678901234567890/);
  assert.equal((replaced.saved as { token?: string })?.token, "new12345678901234567890");
});

test("unpublish tool deletes remote link and clears saved record", async () => {
  const saved = {
    host: "mehusercontent.com",
    token: "tok12345678901234567890",
    url: "https://mehusercontent.com/s/tok12345678901234567890",
    published_version: 3,
    published_state_rev: 0,
    included_state: false,
    published_at_ms: Date.now() - 1000,
    expires_at_ms: FUTURE,
  };

  const ran = await render.tool({
    tool: "unpublish",
    artifact: {
      name: "Board",
      version: 3,
      saved,
      responses: {
        "DELETE https://mehusercontent.com/api/publish/tok12345678901234567890": {
          status: 200,
          json: { deleted: true },
        },
      },
    },
  });
  assert.equal(ran.effects.http?.[0]?.method, "DELETE");
  assert.match((ran.result as { text: string }).text, /Unpublished "Board"/);
});

const NEW_LINK = {
  "POST https://mehusercontent.com/api/publish": {
    status: 201,
    json: {
      token: "abc123def456ghi789jkl01",
      url: "https://mehusercontent.com/s/abc123def456ghi789jkl01",
      expires_at_ms: FUTURE,
    },
  },
};
const LOCK = "publishing/01K6D0000000000000000000A1";

test("a second publish is refused while one is running, and works after it failed", async () => {
  const running = await cache.open();
  const artifact = { id: "01K6D0000000000000000000A1", files: { "index.html": "hi" }, responses: NEW_LINK };
  await running.set(LOCK, "another-click");

  const view = await render.artifact({ artifact, cache: running });
  await assert.rejects(view.click("Make public"), /already being published/);
  const publish = { tool: "publish", args: {}, artifact, idempotency_key: "key-1", cache: running };
  await assert.rejects(render.tool(publish), /already being published/);
  await assert.rejects(render.tool({ tool: "unpublish", artifact, cache: running }), /already being published/);

  await running.clear();
  const down = { ...artifact, responses: { "POST https://mehusercontent.com/api/publish": { status: 503 } } };
  await assert.rejects(render.tool({ ...publish, artifact: down }), /503/);
  assert.equal((await render.tool(publish)).effects.http?.length, 1);
});

test("a publish that began before the link was saved is refused after it", async () => {
  const shared = await cache.open();
  const artifact = { id: "01K6D0000000000000000000A1", files: { "index.html": "hi" }, responses: NEW_LINK };
  const first = await render.tool({ tool: "publish", args: {}, artifact, idempotency_key: "key-1", cache: shared });
  const stale = { tool: "publish", args: {}, artifact, idempotency_key: "key-2", cache: shared };
  await assert.rejects(render.tool(stale), /already being published/);

  const published = { ...artifact, saved: first.saved, responses: { "DELETE https://mehusercontent.com/api/publish/abc123def456ghi789jkl01": { json: {} } } };
  await render.tool({ tool: "unpublish", artifact: published, cache: shared });
  await assert.rejects(render.tool({ tool: "unpublish", artifact: published, cache: shared }), /already being published/);
  assert.equal((await render.tool(stale)).effects.http?.length, 1);
});

test("a publish goes on when it runs again after a restart", async () => {
  const shared = await cache.open();
  await shared.set(LOCK, "key-1");
  const artifact = { id: "01K6D0000000000000000000A1", files: { "index.html": "hi" }, responses: NEW_LINK };
  const ran = await render.tool({ tool: "publish", args: {}, artifact, idempotency_key: "key-1", cache: shared });
  assert.equal(ran.effects.http?.length, 1);
});

const SIGNED_OUT = { signed_in: false };
const LEGACY = { ...PUBLISHED, manage_token: "v1.secret-manage-token" };
const TAKEN_AWAY = {
  "DELETE https://mehusercontent.com/api/publish/abc123def456ghi789jkl01": { status: 200, json: { deleted: true } },
};

test("somebody who isn't signed in is asked to, and can't publish", async () => {
  const view = await render.artifact({ artifact: { version: 1, account: SIGNED_OUT, state: { count: 1 } } });
  assert.match(view.text, /Sign in with GitHub/);
  assert.ok(!/Make public|Include current data/.test(view.text));

  const published = await render.artifact({ artifact: { version: 2, account: SIGNED_OUT, saved: PUBLISHED } });
  assert.match(published.text, /Sign in with GitHub/);
  assert.match(published.text, /abc123def456ghi789jkl01/);
  assert.ok(!/\[Update\]|New link|Unpublish/.test(published.text));
});

test("an agent hears that the person has to sign in first", async () => {
  const artifact = { version: 1, account: SIGNED_OUT, saved: PUBLISHED };
  await assert.rejects(render.tool({ tool: "publish", mode: "describe", args: { include_state: false }, artifact }), /sign in/);
  await assert.rejects(render.tool({ tool: "unpublish", artifact }), /sign in/);
});

test("a link from before sign-ins can be unpublished without one", async () => {
  const artifact = { version: 1, account: SIGNED_OUT, saved: LEGACY, responses: TAKEN_AWAY };
  const after = await (await render.artifact({ artifact })).click("Unpublish");
  assert.equal(after.effects.http?.[0]?.headers?.["X-Manage-Token"], "v1.secret-manage-token");
  const ran = await render.tool({ tool: "unpublish", artifact });
  assert.equal(ran.effects.http?.[0]?.headers?.["X-Manage-Token"], "v1.secret-manage-token");
});

test("a link from before sign-ins is only ever replaced, and says so", async () => {
  const artifact = { version: 2, saved: LEGACY, files: { "index.html": "hi" }, responses: { ...NEW_LINK, ...TAKEN_AWAY } };
  const view = await render.artifact({ artifact });
  assert.ok(!/\[Update\]|Extend 30 days/.test(view.text));
  const after = await view.click("New link");
  assert.deepEqual(after.effects.http?.map((its) => its.method), ["POST", "DELETE"]);

  const args = { include_state: false };
  const asked = await render.tool({ tool: "publish", mode: "describe", args, artifact });
  assert.match(JSON.stringify(asked.result), /Replace public link for/);
  const ran = await render.tool({ tool: "publish", args, artifact });
  assert.deepEqual(ran.effects.http?.map((its) => its.method), ["POST", "DELETE"]);
});

test("an expired link of somebody else doesn't stop a new one", async () => {
  const saved = { ...PUBLISHED, expires_at_ms: Date.now() - 1000 };
  const view = await render.artifact({ artifact: { version: 2, saved, files: { "index.html": "hi" }, responses: NEW_LINK } });
  const after = await view.click("Make public");
  assert.deepEqual(after.effects.http?.map((its) => its.method), ["POST"]);
});

test("a link that was taken down isn't published again by itself", async () => {
  const view = await render.artifact({
    artifact: {
      version: 2,
      saved: PUBLISHED,
      files: { "index.html": "hi" },
      responses: {
        "PUT https://mehusercontent.com/api/publish/abc123def456ghi789jkl01": {
          status: 410,
          json: { code: "taken_down", error: "This link was taken down." },
        },
      },
    },
  });
  await assert.rejects(view.click("Update"), /was taken down/);
});
