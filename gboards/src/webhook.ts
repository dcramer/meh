import { accountOf, type Env } from "./env.ts";

const LARGEST = 1_000_000;

export async function receiveWebhook(request: Request, env: Env): Promise<Response> {
  if (!env.GITHUB_WEBHOOK_SECRET) return new Response(null, { status: 404 });
  const body = await readAtMost(request, LARGEST);
  if (!body) return new Response(null, { status: 413 });
  if (!(await isSigned(body, request.headers.get("X-Hub-Signature-256") ?? "", env.GITHUB_WEBHOOK_SECRET)))
    return new Response(null, { status: 401 });
  if (request.headers.get("X-GitHub-Event") === "github_app_authorization") {
    const { action, sender } = JSON.parse(new TextDecoder().decode(body)) as { action?: string; sender?: { id?: unknown } };
    if (action === "revoked" && typeof sender?.id === "number") await accountOf(env, sender.id).signOut();
  }
  return new Response(null, { status: 204 });
}

async function readAtMost(request: Request, most: number): Promise<Uint8Array | undefined> {
  const parts: Uint8Array[] = [];
  let length = 0;
  for await (const part of request.body ?? []) {
    length += part.byteLength;
    if (length > most) return undefined;
    parts.push(part);
  }
  const body = new Uint8Array(length);
  let at = 0;
  for (const part of parts) {
    body.set(part, at);
    at += part.byteLength;
  }
  return body;
}

async function isSigned(body: Uint8Array, signature: string, secret: string): Promise<boolean> {
  const hex = /^sha256=([0-9a-f]{64})$/.exec(signature)?.[1];
  if (!hex) return false;
  const bytes = Uint8Array.from(hex.match(/../g)!, (byte) => parseInt(byte, 16));
  const key = await crypto.subtle.importKey("raw", new TextEncoder().encode(secret), { name: "HMAC", hash: "SHA-256" }, false, ["verify"]);
  return crypto.subtle.verify("HMAC", key, bytes, body);
}
