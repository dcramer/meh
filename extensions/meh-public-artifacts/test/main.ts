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
