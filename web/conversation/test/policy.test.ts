import assert from "node:assert/strict";
import { test } from "node:test";
import { framePolicy } from "../src/frame-policy.ts";
import { clock, clockOn, duration } from "../src/time.ts";

test("an app with no domains has no network", () => {
  const policy = framePolicy({ asks: [], loads: [] });
  assert.match(policy, /connect-src 'none'/);
  assert.match(policy, /script-src 'unsafe-inline';/);
  assert.doesNotMatch(policy, /https:|\*/);
});

test("declared domains are allowed, and anything else in the list is dropped", () => {
  const named = ["https://api.example.com", "wss://*.example.com:8443", "https://a.test; script-src *", "*", "https:", "http://a.test", "'unsafe-eval'", "data:", "https://*", "https://a.test/path", "https://localhost", "https://192.168.1.1", "https://nas.local:8443"];
  const policy = framePolicy({ asks: named, loads: ["https://cdn.example.com"] });
  assert.match(policy, /connect-src https:\/\/api\.example\.com wss:\/\/\*\.example\.com:8443;/);
  assert.match(policy, /script-src 'unsafe-inline' https:\/\/cdn\.example\.com;/);
  assert.doesNotMatch(policy, /a\.test|unsafe-eval|localhost|192\.168|nas|script-src \*/);
});

test("times", () => {
  const at = (day: number, hour: number) => new Date(2026, 2, day, hour, 30).getTime();
  const c14 = clock(at(4, 14));
  const c00 = clock(at(5, 0));
  assert.equal(c14, new Intl.DateTimeFormat(undefined, { timeStyle: "short" }).format(at(4, 14)));
  assert.equal(clockOn(at(4, 14), at(4, 9)), c14);
  assert.equal(clockOn(at(5, 0), at(4, 23)), `${c00} tomorrow`);
  assert.equal(clockOn(at(3, 14), at(4, 9)), `${c14} yesterday`);
  assert.equal(clockOn(at(8, 14), at(4, 9)), `${c14} on Sunday`);
  assert.equal(clockOn(at(24, 14), at(4, 9)), `${c14} on 24 March`);
  assert.equal(duration(20_000), "less than a minute");
  assert.equal(duration(60_000), "1 minute");
  assert.equal(duration(125 * 60_000), "2 hours");
});
