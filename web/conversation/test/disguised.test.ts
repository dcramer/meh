import assert from "node:assert/strict";
import { test } from "node:test";
import { disguised } from "../src/link-spoof.ts";

test("a link that names another site than it goes to says where it goes", () => {
  for (const [label, url, host] of [
    ["paypal.com", "https://evil.test/", "evil.test"],
    ["paypal.com", "https://evil.test/paypal.com", "evil.test"],
    ["https://github.com/a/b", "https://evil.test/a/b", "evil.test"],
    ["paypal.com", "https://paypal.com.evil.test/", "paypal.com.evil.test"],
    ["bun.sh", "https://evil.test/bun.sh", "evil.test"],
    ["docs.rs", "https://github.com/a/b", "github.com"],
    ["README.md", "https://evil.test/README.md", "evil.test"],
    ["README.md", "https://github.com.evil.test/README.md", "github.com.evil.test"],
    ["paypal.com", "https://github.com/a/paypal.com", "github.com"],
    ["https://paypal.com/a.js", "https://evil.test/a.js", "evil.test"],
  ] as const) assert.equal(disguised(label, url), host, `${label} to ${url}`);
});

test("a name that can only be a file or a project isn't taken for a site", () => {
  for (const [label, url] of [
    ["paypal.com", "https://www.paypal.com/"],
    ["the docs", "https://x.test/"],
    ["Next.js", "https://nextjs.org/docs"],
    ["Three.js Points", "https://threejs.org/docs"],
    ["openapi.json", "https://x.test/v2/openapi.json"],
    ["README.md", "https://github.com/a/b/blob/main/README.md#use"],
    ["install.sh", "https://raw.githubusercontent.com/a/b/main/install.sh"],
    ["mail us", "mailto:a@x.test"],
  ] as const) assert.equal(disguised(label, url), null, `${label} to ${url}`);
});
