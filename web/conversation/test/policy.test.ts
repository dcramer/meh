import assert from "node:assert/strict";
import { test } from "node:test";
import { framePolicy } from "../src/frame-policy.ts";
import { clockOn, duration } from "../src/time.ts";

test("an app with no domains has no network", () => {
  const policy = framePolicy([]);
  assert.match(policy, /connect-src 'none'/);
  assert.match(policy, /script-src 'unsafe-inline';/);
  assert.doesNotMatch(policy, /https:|\*/);
});

test("declared domains are allowed, and anything else in the list is dropped", () => {
  const policy = framePolicy(["https://api.example.com", "wss://*.example.com:8443", "https://a.test; script-src *", "*", "https:", "http://a.test", "'unsafe-eval'", "data:", "https://*", "https://a.test/path", "https://localhost"]);
  assert.match(policy, /connect-src https:\/\/api\.example\.com wss:\/\/\*\.example\.com:8443;/);
  assert.doesNotMatch(policy, /a\.test|unsafe-eval|localhost|script-src \*/);
});

test("times", () => {
  const at = (day: number, hour: number) => new Date(2026, 2, day, hour, 30).getTime();
  assert.equal(clockOn(at(4, 14), at(4, 9)), "14:30");
  assert.equal(clockOn(at(5, 0), at(4, 23)), "00:30 tomorrow");
  assert.equal(clockOn(at(3, 14), at(4, 9)), "14:30 yesterday");
  assert.equal(clockOn(at(8, 14), at(4, 9)), "14:30 on Sunday");
  assert.equal(clockOn(at(24, 14), at(4, 9)), "14:30 on 24 March");
  assert.equal(duration(20_000), "less than a minute");
  assert.equal(duration(60_000), "1 minute");
  assert.equal(duration(125 * 60_000), "2 hours");
});
