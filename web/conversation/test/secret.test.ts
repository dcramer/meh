import assert from "node:assert/strict";
import { test } from "node:test";
import { looksSecret } from "../src/secret.ts";

// Made up, and split so that no scanner mistakes this file for a leak.
const secrets = [
  "sk-ant-" + "api03-abcdefghijklmnopqrstuvwx",
  "use " + "ghp_" + "abcdefghijklmnopqrstuvwxyz0123456789 for now",
  "AKIA" + "ABCDEFGHIJKLMNOP",
  "eyJhbGciOiJIUzI1NiJ9." + "eyJzdWIiOiIxMjM0NSJ9." + "abcdefghijklmnop",
  "-----BEGIN OPENSSH " + "PRIVATE KEY-----",
  "postgres://app:" + "letmein@db.internal/app",
  "the password is hunter2",
  "API_KEY=abc123def",
  "Tr0ub4dor&3",
  "0123456789abcdef".repeat(2),
  "Zk3vQ9xW1mB7tR5yL2nC8pD4",
];

const ordinary = [
  "Generate query data with `cargo sqlx prepare` and commit it",
  "release/2.4, then main",
  "src/auth/refresh.rs:41",
  "https://github.com/acme/api-server/pull/482?diff=split&w=1",
  "da39a3ee5e6b4b0d3255bfef95601890afd80709",
  "3f2504e0-4f89-11d3-9a0c-0305e82c3301",
  "AuthRefreshSingleFlightIntegrationTest",
  "Bump sqlx to 0.9.1",
  "The password field should be a PasswordInput",
  "1",
  "",
];

test("passwords and keys get a warning", () => {
  for (const text of secrets) assert.equal(looksSecret(text), true, text);
});

test("ordinary answers don't", () => {
  for (const text of ordinary) assert.equal(looksSecret(text), false, text);
});
