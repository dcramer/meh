import { spawn } from "node:child_process";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { afterAll, beforeEach, expect, it } from "vitest";
import { type FakeSentry, fakeSentry } from "./fake_sentry.ts";

const ROOT = join(import.meta.dirname, "..");
const SECRET = "s3cret-value";
const sentry: FakeSentry = await fakeSentry();
afterAll(() => sentry.close());
beforeEach(() => sentry.reset());

function run(args: string[], env: Record<string, string>): Promise<{ code: number | null; output: string; ms: number }> {
  return new Promise((done) => {
    const from = performance.now();
    const child = spawn(process.execPath, args, { cwd: ROOT, env: { PATH: process.env.PATH ?? "", ...env } });
    let output = "";
    for (const stream of [child.stdout, child.stderr]) stream.on("data", (chunk) => (output += chunk));
    child.on("close", (code) => done({ code, output, ms: performance.now() - from }));
  });
}

const fails = (how: string): string[] => [
  "--input-type=module",
  "-e",
  `import { startTelemetry } from "./src/telemetry.ts"; await startTelemetry(process.env, []); ${how}`,
];

it.each([
  ["an uncaught error", `setTimeout(() => { throw new TypeError("${SECRET}"); });`],
  ["an unhandled rejection", `Promise.reject(new TypeError("${SECRET}")); setTimeout(() => {}, 60_000);`],
])("reports %s without its message, and still ends the process", async (_, how) => {
  const { code, output } = await run(fails(how), { SENTRY_DSN: sentry.dsn });
  expect(code).toBe(1);
  expect(output).toContain(SECRET);
  expect(sentry.items("event")).toMatchObject([{ payload: { level: "fatal", exception: { values: [{ type: "TypeError", value: "Message withheld" }] } } }]);
  expect(sentry.bodies.join()).not.toContain(SECRET);
});

it("still ends the process on an abort nobody handled", async () => {
  const { code } = await run(fails(`Promise.reject(new DOMException("${SECRET}", "AbortError")); setTimeout(() => {}, 60_000);`), { SENTRY_DSN: sentry.dsn });
  expect(code).toBe(1);
  expect(sentry.bodies.join()).not.toContain(SECRET);
});

it("sends everything about a request before Vercel stops the function", async () => {
  const { output } = await run(["test/vercel_launcher.ts", `/callback?code=${SECRET}`], { SENTRY_DSN: sentry.dsn, VERCEL: "1", VERCEL_ENV: "preview", VERCEL_GIT_COMMIT_SHA: "abc123" });
  expect(output).toContain("start_failed");
  expect(sentry.items("event")).toMatchObject([
    { payload: { release: "abc123", environment: "preview", tags: { operation: "start_failed" }, exception: { values: [{ type: "ReportableError", value: "Set DATABASE_URL" }] } } },
  ]);
  expect(sentry.items("span").flatMap(({ payload }) => payload.items)).toHaveLength(1);
  expect(sentry.bodies.join()).not.toContain(SECRET);
});

it("doesn't load the SDK or send anything without a DSN", async () => {
  const { output } = await run(
    ["--input-type=module", "-e", `import { registerHooks } from "node:module"; registerHooks({ resolve(name, context, next) { if (name.startsWith("@sentry/")) console.log("loaded", name); return next(name, context); } }); const { startTelemetry, captureError } = await import("./src/telemetry.ts"); await startTelemetry(process.env, []); captureError("x", new Error("y")); console.log("done");`],
    {},
  );
  expect(output).toBe("done\n");
});

it("is the same module in each hosted service", async () => {
  const [ours, theirs] = await Promise.all(["meh-identity", "meh-public-artifacts"].map((service) => readFile(join(ROOT, "..", service, "src/telemetry.ts"), "utf8")));
  expect(ours).toBe(theirs);
});
