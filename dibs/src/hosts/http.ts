import type { IncomingMessage, ServerResponse } from "node:http";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";

const LARGEST_BODY = 1_000_000;
const METHODS = new Set(["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"]);

class TooLarge extends Error {}

export function visitorOf(request: IncomingMessage, isBehindProxy: boolean): string {
  const forwarded = isBehindProxy ? [request.headers["x-forwarded-for"]].flat().join(",").split(",").at(-1)?.trim() : "";
  return forwarded || (request.socket.remoteAddress ?? "unknown");
}

export async function readBody(request: IncomingMessage): Promise<Buffer | undefined> {
  if (request.method === "GET" || request.method === "HEAD") return undefined;
  const parts: Buffer[] = [];
  let length = 0;
  for await (const part of request) {
    length += part.length;
    if (length > LARGEST_BODY) throw new TooLarge();
    parts.push(part);
  }
  return Buffer.concat(parts);
}

export async function asRequest(request: IncomingMessage, protocol: string, signal: AbortSignal): Promise<Request | Response> {
  const url = URL.parse(request.url ?? "/", `${protocol}//${request.headers.host}`);
  if (!url || url.username || url.password) return new Response("Wrong address", { status: 400 });
  if (!METHODS.has(request.method ?? "")) return new Response(null, { status: 405 });
  const headers = new Headers();
  for (let at = 0; at < request.rawHeaders.length; at += 2) headers.append(request.rawHeaders[at]!, request.rawHeaders[at + 1]!);
  try {
    const body = await readBody(request);
    return new Request(url, { method: request.method, headers, signal, ...(body ? { body: new Uint8Array(body) } : {}) });
  } catch (error) {
    if (error instanceof TooLarge) return new Response("Too large", { status: 413, headers: { Connection: "close" } });
    throw error;
  }
}

export async function send(answer: Response, response: ServerResponse) {
  if (response.destroyed) return void (await answer.body?.cancel());
  const headers: Record<string, string | string[]> = Object.fromEntries(answer.headers);
  const cookies = answer.headers.getSetCookie();
  if (cookies.length) headers["set-cookie"] = cookies;
  response.writeHead(answer.status, headers);
  if (!answer.body || response.req.method === "HEAD") {
    await answer.body?.cancel();
    response.end();
    return;
  }
  response.flushHeaders();
  await pipeline(Readable.fromWeb(answer.body as any), response);
}
