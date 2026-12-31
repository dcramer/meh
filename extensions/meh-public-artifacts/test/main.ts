import { assert, render, test } from "meh/test";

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
  assert.match(view.text, /Publish publicly/);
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
            manage_token: "v1.secret-manage-token",
            url: "https://mehusercontent.com/s/abc123def456ghi789jkl01",
            expires_at_ms: FUTURE,
          },
        },
      },
    },
  });

  const after = await view.click("Publish publicly");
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
    manage_token: "v1.secret-manage-token",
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
  assert.match(view.text, /v2 ready · published link is v1/);
  assert.match(view.text, /\[Update link\]/);

  const after = await view.click("Update link");
  assert.equal(after.effects.http?.[0]?.method, "PUT");
  assert.equal(after.effects.http?.[0]?.headers?.Authorization, "Bearer v1.secret-manage-token");
  assert.match(after.text, /Public · v2/);
});

test("unpublish deletes remote blob and clears saved record", async () => {
  const saved = {
    host: "mehusercontent.com",
    token: "abc123def456ghi789jkl01",
    manage_token: "v1.secret-manage-token",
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
  assert.match(after.text, /Publish publicly/);
});

const PUBLISHED = {
  host: "mehusercontent.com",
  token: "abc123def456ghi789jkl01",
  manage_token: "v1.secret-manage-token",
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
            manage_token: "v1.new-manage-token",
            url: "https://mehusercontent.com/s/new123def456ghi789jkl02",
            expires_at_ms: FUTURE,
          },
        },
      },
    },
  });
  const after = await view.click("New link");
  assert.deepEqual(after.effects.http?.map((its) => its.method), ["POST", "DELETE"]);
  assert.equal(after.effects.http?.[1]?.headers?.Authorization, "Bearer v1.secret-manage-token");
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
            manage_token: "v1.new-manage-token",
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
