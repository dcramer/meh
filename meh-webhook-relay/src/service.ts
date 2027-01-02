import { decodeJwt } from "jose";
import { type Publisher, UnknownSigningKeyError, verifyAccessToken } from "./access_token.ts";
import type { RunInBackground } from "./background.ts";
import type { Config } from "./config.ts";
import { Connections, RECONNECT_EARLY_MS } from "./connections.ts";
import { bearerOf, isEqual } from "./crypto.ts";
import { Deliveries } from "./deliveries.ts";
import { LARGEST_HEADERS, senderHeaders, sizeOf } from "./headers.ts";
import { logFailure } from "./log.ts";
import type { MessageBus } from "./message_bus.ts";
import { Suspensions } from "./suspensions.ts";
import { type Answer, isAddress, isDeliveryId, LARGEST_ANSWER_REQUEST, LARGEST_CONNECT_BODY, parseAnswer, parseConnect, parseModeration } from "./wire.ts";

export const MOST_CONNECTS_A_MINUTE = 20;
export const MOST_WEBHOOKS_A_MINUTE = 300;
export const RETRY_AFTER_SECONDS = 30;
export const LONGEST_BODY_MS = 10_000;
const LARGEST_ADMIN_BODY = 8 * 1024;
const MINUTE_SECONDS = 60;

const HEADERS = {
  "Cache-Control": "no-store",
  "Content-Security-Policy": "default-src 'none'; sandbox; frame-ancestors 'none'",
  "X-Content-Type-Options": "nosniff",
  "Referrer-Policy": "no-referrer",
  "X-Robots-Tag": "noindex, nofollow, noarchive",
};
const WITHOUT_A_BODY = new Set([204, 205]);

const json = (body: unknown, status = 200): Response => Response.json(body, { status, headers: HEADERS });

function refused(status: number, code: string, error: string, retryAfterSeconds?: number): Response {
  const response = json({ code, error }, status);
  if (retryAfterSeconds !== undefined) response.headers.set("Retry-After", String(retryAfterSeconds));
  return response;
}

const unauthorized = (): Response => refused(401, "unauthorized", "Unauthorized");
const notFound = (): Response => refused(404, "not_found", "Not found");
const unavailable = (): Response => refused(503, "unavailable", "The webhook relay is temporarily unavailable. Try again in a minute.", RETRY_AFTER_SECONDS);

const signedOut = (): Response => refused(401, "signed_out", "Sign in again to use the webhook relay.");
const suspended = (): Response =>
  refused(403, "suspended", "This account no longer has access to the webhook relay. If you think this is a mistake, contact support@meh.tools.");

function isBearer(request: Request, secret: string | undefined): boolean {
  const given = bearerOf(request.headers);
  return given !== undefined && secret !== undefined && isEqual(given, secret);
}

class HttpError extends Error {
  readonly response: Response;

  constructor(response: Response) {
    super(`HTTP ${response.status}`);
    this.response = response;
  }
}

async function readBody(request: Request, largest: number): Promise<Uint8Array> {
  const tooLarge = (): HttpError => new HttpError(refused(413, "too_large", `The request body exceeds the limit of ${largest.toLocaleString("en-US")} bytes.`));
  if (Number(request.headers.get("Content-Length")) > largest) throw tooLarge();
  if (!request.body) return new Uint8Array();
  const reader = request.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  let isLate = false;
  const timer = setTimeout(() => {
    isLate = true;
    void reader.cancel().catch(() => {});
  }, LONGEST_BODY_MS);
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (isLate) throw new HttpError(refused(408, "too_slow", "The request timed out while the relay was receiving the request body."));
      if (done) return Buffer.concat(chunks);
      size += value.byteLength;
      if (size > largest) {
        void reader.cancel().catch(() => {});
        throw tooLarge();
      }
      chunks.push(value);
    }
  } finally {
    clearTimeout(timer);
  }
}

export class WebhookRelayService {
  readonly #config: Config;
  readonly #bus: MessageBus;
  readonly #suspensions: Suspensions;
  readonly #connections: Connections;
  readonly #deliveries: Deliveries;

  constructor(config: Config, bus: MessageBus, runInBackground: RunInBackground = () => {}) {
    this.#config = config;
    this.#bus = bus;
    this.#suspensions = new Suspensions(bus);
    this.#connections = new Connections(bus, this.#suspensions, config.publicUrl, runInBackground);
    this.#deliveries = new Deliveries(bus, runInBackground);
  }

  async handle(request: Request): Promise<Response> {
    const { pathname, search } = new URL(request.url);
    const [, area = "", name = "", id = "", ...more] = pathname.split("/");
    const route = `${area}/${name}`;
    if (more.length) return notFound();
    try {
      return await this.#route(request, route, id, search);
    } catch (error) {
      if (error instanceof HttpError) return error.response;
      if (error instanceof UnknownSigningKeyError) {
        logFailure("unknown_signing_key", error);
        return refused(403, "unknown_signing_key", "The webhook relay requires an update to verify your sign-in.");
      }
      logFailure("request_failed", error, { route });
      return unavailable();
    }
  }

  async #route(request: Request, route: string, id: string, search: string): Promise<Response> {
    const isRead = request.method === "GET" || request.method === "HEAD";
    const isPost = request.method === "POST";
    switch (route) {
      case "api/me":
        return isRead && !id ? json({ login: (await this.#signedIn(request)).login }) : notFound();
      case "v1/health":
        if (!isRead || id) return notFound();
        await this.#bus.ping();
        return json({ ok: true });
      case "v1/connect":
        return isPost && !id ? this.#connect(request) : notFound();
      case "v1/hooks":
        return isAddress(id) ? this.#receive(request, id, search) : notFound();
      case "v1/answers":
        return isPost && isDeliveryId(id) ? this.#answer(request, id) : notFound();
      case "cron/cleanup":
        return isRead && !id ? this.#cleanUp(request) : notFound();
      case "admin/suspend":
      case "admin/unsuspend":
        return isPost && !id ? this.#moderate(request, route === "admin/suspend") : notFound();
      default:
        return notFound();
    }
  }

  async #signedIn(request: Request): Promise<Publisher & { expiresAtMs: number }> {
    const token = bearerOf(request.headers);
    const account = token && (await verifyAccessToken(token, this.#config.publicUrl, this.#config.identity, Date.now()));
    if (!account) throw new HttpError(signedOut());
    return { ...account, expiresAtMs: decodeJwt(token).exp! * 1000 };
  }

  async #allowed(request: Request): Promise<Publisher & { expiresAtMs: number }> {
    const account = await this.#signedIn(request);
    const allowed = this.#config.allowedGitHubIds;
    if (allowed !== "everyone" && !allowed.has(account.githubId)) {
      throw new HttpError(refused(403, "not_allowed", `${account.login} isn’t allowed to use this webhook relay.`));
    }
    if (await this.#suspensions.has(account)) throw new HttpError(suspended());
    return account;
  }

  async #limit(name: string, most: number): Promise<void> {
    const seconds = Math.floor(Date.now() / 1000);
    const count = await this.#bus.increment(`rate:${name}:${Math.floor(seconds / MINUTE_SECONDS)}`, MINUTE_SECONDS * 2);
    if (count > most) throw new HttpError(refused(429, "too_many_requests", "Too many requests. Try again in a minute.", MINUTE_SECONDS - (seconds % MINUTE_SECONDS)));
  }

  async #connect(request: Request): Promise<Response> {
    const { expiresAtMs: tokenExpiresAtMs, ...account } = await this.#allowed(request);
    if (tokenExpiresAtMs - Date.now() <= RECONNECT_EARLY_MS) return signedOut();
    await this.#limit(`connect:${account.account}`, MOST_CONNECTS_A_MINUTE);
    const asked = parseConnect(await readBody(request, LARGEST_CONNECT_BODY));
    if (!asked) return refused(400, "invalid", "Provide 1 to 200 unique keys. Each key must be 32 bytes before base64url encoding.");
    const opened = await this.#connections.open({ account, keys: asked.keys, tokenExpiresAtMs, signal: request.signal });
    if (opened === "suspended") return suspended();
    return new Response(opened, {
      headers: { ...HEADERS, "Cache-Control": "no-store, no-transform", "Content-Type": "application/x-ndjson", "X-Accel-Buffering": "no" },
    });
  }

  async #receive(request: Request, address: string, search: string): Promise<Response> {
    const disconnected = (): Response => refused(503, "disconnected", "The webhook receiver is offline. Retry the request later.", RETRY_AFTER_SECONDS);
    if (!(await this.#deliveries.isConnected(address))) return disconnected();
    await this.#limit(`address:${address}`, MOST_WEBHOOKS_A_MINUTE);
    const headers = senderHeaders(request.headers);
    const query = search.slice(1);
    if (sizeOf(headers) + query.length > LARGEST_HEADERS) return refused(431, "headers_too_large", `The request headers exceed the limit of ${LARGEST_HEADERS.toLocaleString("en-US")} bytes.`);
    const body = Buffer.from(await readBody(request, this.#config.maxBodyBytes)).toString("base64");
    const answer = await this.#deliveries.send({ address, method: request.method, query, headers, body });
    if (answer === "disconnected") return disconnected();
    if (answer === "unanswered") return refused(503, "unanswered", "The webhook receiver didn’t respond in time. Retry the request later.", RETRY_AFTER_SECONDS);
    return responseOf(answer, request.method);
  }

  async #answer(request: Request, deliveryId: string): Promise<Response> {
    await this.#allowed(request);
    const answer = parseAnswer(await readBody(request, LARGEST_ANSWER_REQUEST));
    if (!answer) return refused(400, "invalid", "Send a status of 200 to 299 or 400 to 599, and optionally headers and a body as base64");
    return (await this.#deliveries.answer(deliveryId, answer)) ? json({}) : refused(404, "not_waiting", "The request is no longer pending.");
  }

  async #cleanUp(request: Request): Promise<Response> {
    if (!isBearer(request, this.#config.cronSecret)) return unauthorized();
    await this.#bus.cleanUp();
    return json({ ok: true });
  }

  async #moderate(request: Request, isSuspending: boolean): Promise<Response> {
    if (!isBearer(request, this.#config.adminSecret)) return unauthorized();
    const who = parseModeration(await readBody(request, LARGEST_ADMIN_BODY));
    if (!who) return refused(400, "invalid", "Send an account, a github_id or both");
    await (isSuspending ? this.#suspensions.add(who) : this.#suspensions.remove(who));
    return json({ account: { id: who.account ?? null, github_id: who.githubId ?? null, is_suspended: await this.#suspensions.has(who) } });
  }
}

function responseOf({ status, headers, body }: Answer, method: string): Response {
  const isEmpty = WITHOUT_A_BODY.has(status) || method === "HEAD" || !body;
  const response = new Response(isEmpty ? null : Buffer.from(body, "base64"), { status, headers: HEADERS });
  if (!isEmpty) response.headers.set("Content-Type", "text/plain; charset=utf-8");
  for (const [name, value] of headers) response.headers.set(name, value);
  return response;
}
