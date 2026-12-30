import { spawn } from "node:child_process";
import { createPrivateKey, generateKeyPairSync } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, it } from "vitest";
import { freePort } from "./harness.ts";

it("creates the app from GitHub's answer, and keeps its keys in a private file", async () => {
  const pem = generateKeyPairSync("rsa", { modulusLength: 2048 }).privateKey.export({ type: "pkcs1", format: "pem" });
  const github = createServer((request, response) => {
    response.statusCode = request.url === "/app-manifests/good/conversions" && request.method === "POST" ? 201 : 404;
    response.end(JSON.stringify({ client_id: "Iv1.x", client_secret: "s", slug: "board-x", webhook_secret: null, pem }));
  }).listen(0, "127.0.0.1");
  await new Promise((resolve) => github.once("listening", resolve));
  const port = await freePort();
  const here = `http://localhost:${port}`;
  const folder = mkdtempSync(join(tmpdir(), "gboards-"));
  const out = join(folder, "keys");
  const setup = spawn(process.execPath, ["scripts/setup.mjs"], {
    env: { ...process.env, SETUP_GITHUB_API: `http://127.0.0.1:${(github.address() as any).port}`, SETUP_PORT: String(port), SETUP_OUT: out, PUBLIC_URL: "https://board.example" },
  });
  try {
    await new Promise((resolve) => setup.stdout.once("data", resolve));
    const page = await (await fetch(here)).text();
    const manifest = JSON.parse(/name="manifest" value="([^"]+)"/.exec(page)![1]!.replace(/&#(\d+);/g, (_, code) => String.fromCharCode(code)));
    expect(manifest).toMatchObject({
      callback_urls: ["https://board.example/callback"],
      setup_url: "https://board.example/sign-in",
      default_permissions: { metadata: "read" },
      hook_attributes: { url: "https://board.example/webhook" },
    });
    const state = /state=([0-9a-f]+)/.exec(page)![1];
    expect((await fetch(`${here}/created?code=good&state=guessed`)).status).toBe(400);
    expect((await fetch(`${here}/created?code=bad&state=${state}`)).status).toBe(502);
    const done = await fetch(`${here}/created?code=good&state=${state}`);
    expect(await done.text()).toContain("https://github.com/apps/board-x/installations/new");
    const kept = readFileSync(out, "utf8");
    expect(kept).toContain('GITHUB_CLIENT_ID="Iv1.x"');
    const key = /GITHUB_PRIVATE_KEY="([^"]+)"/.exec(kept)![1]!;
    expect(createPrivateKey({ key: Buffer.from(key, "base64"), format: "der", type: "pkcs8" }).asymmetricKeyType).toBe("rsa");
    expect(statSync(out).mode & 0o777).toBe(0o600);
  } finally {
    setup.kill();
    github.close();
    rmSync(folder, { recursive: true });
  }
});
