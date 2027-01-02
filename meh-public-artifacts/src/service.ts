import { type Publisher, UnknownSigningKeyError, verifyAccessToken } from "./access_token.ts";
import type { Config } from "./config.ts";
import { bearerOf, isEqual, isLegacyManageToken, isLinkToken, sha256 } from "./crypto.ts";
import { checkConnection, type Database } from "./database.ts";
import { MAX_COMPRESSED_BYTES, ValidationError, validateGzippedHtml } from "./gzip.ts";
import { LegacyLinks } from "./legacy_links.ts";
import { createSchema, MOST_LIVE_LINKS, MOST_UPLOADS_AN_HOUR, type PublicationRecord, Publications, type Published, Refusal, type RefusalCode, type Upload } from "./publications.ts";
import { Reports } from "./reports.ts";
import { type SendReport, sentryFeedback } from "./sentry_feedback.ts";
import { type BlobStore, tracedStore } from "./store.ts";
import { captureError, count, log, monitorDaily, RequestInterruptedError, tracedDatabase } from "./telemetry.ts";

export const READ_CACHE_SECONDS = 60;
const LARGEST_ADMIN_BODY = 8 * 1024;
const LARGEST_REPORT_BODY = 16 * 1024;
const LONGEST_REASON = 500;
const LONGEST_REPORT = 2000;
const EMAIL = /^[^\s@]+@[^\s@]+$/;
const LONGEST_EMAIL = 254;
const REQUEST_KEY = /^[A-Za-z0-9._:~-]{16,128}$/;
const MANAGE_TOKEN_HEADER = "X-Manage-Token";
const LEGACY_MANAGE_TOKEN = /^v1\./;
const LONGEST_CLEANUP_MINUTES = 2;

const ROUTES = [
  "GET /api/health",
  "GET /api/me",
  "POST /api/publish",
  "PUT /api/publish/:token",
  "DELETE /api/publish/:token",
  "POST /api/report",
  "GET /api/cron/cleanup",
  "POST /api/cron/cleanup",
  "POST /admin/who",
  "POST /admin/remove",
  "POST /admin/suspend",
  "POST /admin/unsuspend",
  "GET /b/:token.bin",
  "HEAD /b/:token.bin",
];
const UNKNOWN_ROUTE = "unknown route";
export const UNTRACED_ROUTES: readonly string[] = ["GET /api/health", UNKNOWN_ROUTE];

export function routeOf(request: Request): string {
  const path = new URL(request.url).pathname.replace(/^\/b\/[^/]+\.bin$/, "/b/:token.bin").replace(/^\/api\/publish\/[^/]+$/, "/api/publish/:token");
  const asked = `${request.method} ${path}`;
  return ROUTES.find((route) => route === asked) ?? UNKNOWN_ROUTE;
}

const REFUSED: Record<RefusalCode, { status: number; error: string }> = {
  suspended: { status: 403, error: "This account can’t publish here anymore. Write to support@meh.tools if that’s wrong." },
  other_owner: { status: 403, error: "You can’t change this link. Sign in with the GitHub account that published it." },
  not_found: { status: 404, error: "This link is gone or has expired." },
  taken_down: { status: 410, error: "This link was taken down. Write to support@meh.tools if that’s wrong." },
  key_reused: { status: 409, error: "This Idempotency-Key was used for something else." },
  too_many_links: { status: 429, error: `You have ${MOST_LIVE_LINKS} public links. Unpublish one first.` },
  too_many_uploads: { status: 429, error: `You can publish ${MOST_UPLOADS_AN_HOUR} times an hour. Try again later.` },
  try_again: { status: 409, error: "That took too long. Try again." },
};

const HEADERS = {
  "Cache-Control": "no-store",
  "X-Content-Type-Options": "nosniff",
  "Referrer-Policy": "no-referrer",
  "X-Robots-Tag": "noindex, nofollow, noarchive",
};

const json = (body: unknown, status = 200): Response => Response.json(body, { status, headers: HEADERS });
const refused = (status: number, code: string, error: string): Response => json({ code, error }, status);
const notFound = (): Response => refused(404, "not_found", "Not found");

class HttpError extends Error {
  readonly response: Response;

  constructor(response: Response) {
    super(`HTTP ${response.status}`);
    this.response = response;
  }
}

async function readBody(request: Request, largest: number): Promise<Uint8Array> {
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    for await (const chunk of request.body ?? []) {
      size += chunk.byteLength;
      if (size > largest) throw new ValidationError(`The body is larger than ${largest} bytes`, 413);
      chunks.push(chunk);
    }
  } catch (error) {
    if (error instanceof ValidationError) throw error;
    throw new RequestInterruptedError("The request's body ended early", { cause: error });
  }
  return Buffer.concat(chunks);
}

async function readUpload(request: Request): Promise<Upload> {
  const { compressed } = await validateGzippedHtml(await readBody(request, MAX_COMPRESSED_BYTES));
  return { body: compressed, sha256: sha256(compressed) };
}

function readRequestKey(request: Request): string | undefined {
  const key = request.headers.get("Idempotency-Key") || undefined;
  if (key !== undefined && !REQUEST_KEY.test(key)) {
    throw new ValidationError("Idempotency-Key has to be 16 to 128 URL-safe characters", 400);
  }
  return key;
}

export interface Dependencies {
  config: Config;
  database: Database;
  store: BlobStore;
  now?: () => number;
  sendReport?: SendReport;
}

export class PublishingService {
  readonly #config: Config;
  readonly #database: Database;
  readonly #publications: Publications;
  readonly #legacy: LegacyLinks;
  readonly #reports: Reports | undefined;
  readonly #now: () => number;

  private constructor({ config, database: untracedDatabase, store: untracedStore, now = Date.now, sendReport }: Dependencies) {
    const database = tracedDatabase(untracedDatabase);
    const store = tracedStore(untracedStore);
    this.#config = config;
    this.#database = database;
    this.#publications = new Publications(database, store, now);
    this.#legacy = new LegacyLinks(store, now);
    const send = sendReport ?? (config.reportsTo && sentryFeedback(config.reportsTo, now));
    this.#reports = send && new Reports(database, send, now);
    this.#now = now;
  }

  static async start(dependencies: Dependencies): Promise<PublishingService> {
    await createSchema(tracedDatabase(dependencies.database));
    log("info", "service_started");
    return new PublishingService(dependencies);
  }

  async handle(request: Request): Promise<Response> {
    const { pathname } = new URL(request.url);
    if (request.url.includes("?") && pathname.startsWith("/b/")) return notFound();
    try {
      return await this.#route(request, pathname);
    } catch (error) {
      if (error instanceof HttpError) return error.response;
      if (error instanceof Refusal) return refused(REFUSED[error.code].status, error.code, REFUSED[error.code].error);
      if (error instanceof ValidationError) return refused(error.status, "invalid", error.message);
      if (error instanceof UnknownSigningKeyError) {
        console.error("unknown_signing_key", error.message);
        log("warn", "unknown_signing_key");
        return refused(403, "unknown_signing_key", "This publishing server can’t check your sign-in. It has to be updated.");
      }
      console.error("request_failed", request.method, pathname, error);
      captureError("request_failed", error);
      return refused(503, "unavailable", "Publishing doesn’t work right now. Try again in a minute.");
    }
  }

  async #route(request: Request, pathname: string): Promise<Response> {
    const [, area = "", name = "", token = "", ...more] = pathname.split("/");
    if (more.length) return notFound();
    const isRead = request.method === "GET" || request.method === "HEAD";
    switch (`${area}/${name}`) {
      case "api/health":
        return isRead && !token ? this.#checkHealth() : notFound();
      case "api/me":
        return isRead && !token ? json({ login: (await this.#publisher(request)).login }) : notFound();
      case "api/publish":
        return this.#publishing(request, token);
      case "api/report":
        return request.method === "POST" && !token ? this.#report(request) : notFound();
      case "api/cron":
        return (isRead || request.method === "POST") && token === "cleanup" ? this.#cleanUp(request) : notFound();
      case "admin/who":
      case "admin/remove":
      case "admin/suspend":
      case "admin/unsuspend":
        return request.method === "POST" && !token ? this.#moderate(request, name) : notFound();
      default:
        return area === "b" && name.endsWith(".bin") && isRead && !token ? this.#read(name.replace(/\.bin$/, "")) : notFound();
    }
  }

  async #checkHealth(): Promise<Response> {
    await checkConnection(this.#database);
    return json({ ok: true });
  }

  async #publisher(request: Request): Promise<Publisher> {
    const given = bearerOf(request.headers);
    const publisher = given && (await verifyAccessToken(given, this.#config.publicUrl, this.#config.identity, this.#now()));
    if (!publisher) {
      throw new HttpError(
        given && !LEGACY_MANAGE_TOKEN.test(given)
          ? refused(401, "signed_out", "Sign in again to publish.")
          : refused(401, "sign_in_needed", "Publishing needs a sign-in now. Update meh to publish."),
      );
    }
    return publisher;
  }

  async #writer(request: Request): Promise<Publisher> {
    if (this.#config.isClosed) throw new HttpError(refused(403, "closed", "Publishing is closed for now."));
    const publisher = await this.#publisher(request);
    const allowed = this.#config.allowedGitHubIds;
    if (allowed !== "everyone" && !allowed.has(publisher.githubId)) {
      throw new HttpError(refused(403, "not_allowed", `${publisher.login} isn’t allowed to publish on this server.`));
    }
    return publisher;
  }

  async #publishing(request: Request, token: string): Promise<Response> {
    if (request.method === "POST" && !token) {
      const publisher = await this.#writer(request);
      const requestKey = readRequestKey(request);
      const answer = this.#published(await this.#publications.publish(publisher, await readUpload(request), requestKey));
      if (requestKey) answer.headers.set("X-Meh-Idempotent", "1");
      return answer;
    }
    if (!isLinkToken(token)) return notFound();
    if (request.method === "PUT") {
      const publisher = await this.#writer(request);
      return this.#published(await this.#publications.update(publisher, token, await readUpload(request)));
    }
    if (request.method === "DELETE") return this.#unpublish(request, token);
    return refused(405, "invalid", "Method not allowed");
  }

  #published({ token, expiresAtMs, isNew }: Published): Response {
    count("page_published", { "meh.action": isNew ? "create" : "update" });
    return json({ token, url: `${this.#config.publicUrl}/s/${token}`, expires_at_ms: expiresAtMs }, isNew ? 201 : 200);
  }

  async #unpublish(request: Request, token: string): Promise<Response> {
    const managing = request.headers.get(MANAGE_TOKEN_HEADER) ?? bearerOf(request.headers);
    if (managing && LEGACY_MANAGE_TOKEN.test(managing)) {
      if (!isLegacyManageToken(this.#config.legacySecrets, token, managing)) return refused(403, "other_owner", REFUSED.other_owner.error);
      return json({ deleted: await this.#legacy.delete(token) });
    }
    const publisher = await this.#publisher(request);
    if (!(await this.#publications.find(token)) && (await this.#legacy.isLive(token))) throw new Refusal("other_owner");
    return json({ deleted: await this.#publications.unpublish(publisher, token) });
  }

  async #read(token: string): Promise<Response> {
    if (!isLinkToken(token)) return notFound();
    const found = await this.#publications.read(token);
    const body = found.isKnown ? found.body : await this.#legacy.read(token);
    if (!body) return notFound();
    return new Response(Buffer.from(body), {
      headers: {
        ...HEADERS,
        "Cache-Control": `public, max-age=0, s-maxage=${READ_CACHE_SECONDS}, must-revalidate`,
        "Content-Type": "application/octet-stream",
        "Content-Security-Policy": "default-src 'none'; sandbox",
      },
    });
  }

  async #report(request: Request): Promise<Response> {
    if (!this.#reports) return notFound();
    const asked = parseReport(await readBody(request, LARGEST_REPORT_BODY));
    if (!asked) return refused(400, "invalid", "Check the email address and try again.");
    const { token, message, email } = asked;
    const found = await this.#publications.find(token);
    const isLive = found ? !found.removedAt && found.expiresAt.getTime() > this.#now() : await this.#legacy.isLive(token);
    if (!isLive) return refused(404, "not_found", "This page is no longer shared.");
    const link = `${this.#config.publicUrl}/s/${token}`;
    try {
      const outcome = await this.#reports.send(token, { link, message, ...(email ? { email } : {}) });
      count("report", { "meh.outcome": outcome });
      return outcome === "sent" ? json({}) : refused(429, "reported_enough", "This page was already reported. Thank you.");
    } catch (error) {
      console.error("report_failed", error);
      count("report", { "meh.outcome": "failed" });
      captureError("report_failed", error);
      return refused(503, "unavailable", "Couldn’t send report. Try again in a minute.");
    }
  }

  async #cleanUp(request: Request): Promise<Response> {
    this.#requireSecret(request, this.#config.cronSecret);
    const deleted = await monitorDaily("public-artifacts-cleanup", LONGEST_CLEANUP_MINUTES, async () => {
      await this.#reports?.cleanUp();
      return (await this.#publications.cleanUp()) + (await this.#legacy.deleteExpired());
    });
    log("info", "cleanup_finished", { "meh.deleted": deleted });
    return json({ deleted });
  }

  #requireSecret(request: Request, secret: string): void {
    const given = bearerOf(request.headers);
    if (!given || !isEqual(given, secret)) throw new HttpError(refused(401, "unauthorized", "Unauthorized"));
  }

  async #moderate(request: Request, action: string): Promise<Response> {
    this.#requireSecret(request, this.#config.adminSecret);
    const asked = parseModeration(await readBody(request, LARGEST_ADMIN_BODY));
    if (!asked) return refused(400, "invalid", "Send a token or an account, and a reason to remove or suspend");
    const { token, reason, githubId } = asked;
    const found = token === undefined ? undefined : await this.#publications.find(token);
    const isLegacy = token !== undefined && !found?.account && (await this.#legacy.isLive(token));
    const account = asked.account ?? found?.account ?? undefined;
    if (!account && !found && !isLegacy) return refused(404, "not_found", "No such link");

    switch (action) {
      case "remove":
        if (!reason || token === undefined) return refused(400, "invalid", "Send a token and a reason");
        if (account) await this.#publications.removeByOperator(token, reason);
        else {
          await this.#publications.recordLegacyRemoval(token, reason);
          await this.#legacy.delete(token);
        }
        break;
      case "suspend":
        if (!reason) return refused(400, "invalid", "Send a reason");
        if (!account) return refused(409, "no_owner", "This link was published before sign-ins were required, so it has no owner. Remove it instead");
        await this.#publications.suspend(account, reason, githubId);
        break;
      case "unsuspend":
        if (!account) return refused(409, "no_owner", "This link was published before sign-ins were required, so it has no owner");
        await this.#publications.unsuspend(account, githubId);
        break;
    }
    log("info", "link_moderated", { "meh.action": action });
    return json({
      link: token === undefined ? null : linkOf(token, await this.#publications.find(token)),
      account: account
        ? {
            id: account,
            live_links: await this.#publications.countLive(account),
            is_suspended: await this.#publications.isSuspended(account, githubId),
            blobs_left: await this.#publications.countUndeletedBlobs(account),
          }
        : null,
    });
  }
}

const linkOf = (token: string, found: PublicationRecord | undefined) => ({
  token,
  is_legacy: !found?.account,
  login: found?.login ?? null,
  github_id: found?.githubId ?? null,
  created_at: found?.createdAt ?? null,
  updated_at: found?.updatedAt ?? null,
  expires_at: found?.expiresAt ?? null,
  removed_at: found?.removedAt ?? null,
  removed_by: found?.removedBy ?? null,
  reason: found?.reason ?? null,
});

function parseReport(body: Uint8Array): { token: string; message: string; email?: string } | undefined {
  try {
    const { token, message, email } = JSON.parse(Buffer.from(body).toString("utf8")) as Record<string, unknown>;
    if (typeof token !== "string" || !isLinkToken(token) || typeof message !== "string") return undefined;
    const words = message.trim();
    if (!words || words.length > LONGEST_REPORT) return undefined;
    if (email === undefined || email === "") return { token, message: words };
    return typeof email === "string" && email.length <= LONGEST_EMAIL && EMAIL.test(email) ? { token, message: words, email } : undefined;
  } catch {
    return undefined;
  }
}

function parseModeration(body: Uint8Array): { token?: string; account?: string; githubId?: number; reason?: string } | undefined {
  try {
    const { token, account, github_id: githubId, reason } = JSON.parse(Buffer.from(body).toString("utf8")) as Record<string, unknown>;
    const isToken = typeof token === "string" && isLinkToken(token);
    const isAccount = typeof account === "string" && account.length > 0;
    if (isToken === isAccount) return undefined;
    return {
      ...(isToken ? { token } : { account: account as string }),
      ...(typeof githubId === "number" && Number.isSafeInteger(githubId) ? { githubId } : {}),
      ...(typeof reason === "string" && reason.trim() ? { reason: reason.trim().slice(0, LONGEST_REASON) } : {}),
    };
  } catch {
    return undefined;
  }
}
