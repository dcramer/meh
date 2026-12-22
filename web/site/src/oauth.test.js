import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const LARGEST_THAT_SERVERS_READ = 5 * 1024;
const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");

test("a server finds who meh is at the exact address it names, without a redirect", () => {
  const written = read("../public/oauth/client-metadata.json");
  const { client_id } = JSON.parse(written);
  assert.equal(client_id, "https://meh.tools/oauth/client-metadata.json");
  assert.ok(written.length < LARGEST_THAT_SERVERS_READ);

  const { trailingSlash, cleanUrls, redirects } = JSON.parse(read("../vercel.json"));
  assert.ok(!trailingSlash && !cleanUrls);
  assert.deepEqual(redirects.filter(({ source }) => source.startsWith("/oauth") || source.startsWith("/:")), []);
});
