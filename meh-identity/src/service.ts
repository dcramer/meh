import { ACCESS_TOKEN_SECONDS, accessTokenSigner, CLIENT_ID, type SignAccessToken } from "./access_token.ts";
import { Accounts, createSchema, type Granted } from "./accounts.ts";
import { type AuthorizeRequest, onlyValue, parseAuthorizeRequest } from "./authorize_request.ts";
import type { Config } from "./config.ts";
import { challengeOf, isBearer, isEqual, randomSecret, seal, unseal } from "./crypto.ts";
import { checkConnection, type Database } from "./database.ts";
import { ExpectedRefusalError, type GitHubApp, gitHubAuthorizeUrl, GitHubError, type GitHubUser, readGitHubUser } from "./github.ts";
import { messagePage, SECURITY_HEADERS, signInPage } from "./pages.ts";
import { captureError, count, log, monitorDaily, RequestInterruptedError, tracedDatabase } from "./telemetry.ts";

export const YOUNGEST_GITHUB_ACCOUNT_MS = 7 * 24 * 60 * 60_000;
const SIGN_IN_SECONDS = 10 * 60;
const LARGEST_BODY = 8 * 1024;
const LONGEST_REASON = 500;
const OPENED_IN_A_BROWSER = ["/authorize", "/callback"];
const COOKIE = "__Host-meh-sign-in";
const VERIFIER = /^[A-Za-z0-9._~-]{43,128}$/;
const LONGEST_CLEANUP_MINUTES = 1;

const ROUTES = [
  "GET /",
  "GET /health",
  "GET /authorize",
  "GET /callback",
  "POST /token",
  "POST /revoke",
  "POST /admin/block",
  "POST /admin/unblock",
  "GET /cron/cleanup",
] as const;
type Route = (typeof ROUTES)[number];
export const UNKNOWN_ROUTE = "unknown route";
export const UNTRACED_ROUTES: readonly string[] = ["GET /health", UNKNOWN_ROUTE];

export function routeOf(request: Request): Route | typeof UNKNOWN_ROUTE {
  const asked = `${request.method} ${new URL(request.url).pathname}`;
  return ROUTES.find((route) => route === asked) ?? UNKNOWN_ROUTE;
}

interface PendingSignIn {
  request: AuthorizeRequest;
  state: string;
  verifier: string;
  endsMs: number;
}

type Handler = (request: Request, url: URL) => Promise<Response>;

const json = (body: unknown, status = 200): Response => Response.json(body, { status, headers: SECURITY_HEADERS });
const refused = (error: string, status = 400): Response => json({ error }, status);
const startAgain = (): Response => messagePage("This sign-in expired", "Start again in meh.", 400);

function redirect(to: string, cookie: string): Response {
  return new Response(null, { status: 302, headers: { ...SECURITY_HEADERS, Location: to, "Set-Cookie": cookie } });
}

const cookieOf = (value: string, seconds: number): string => `${COOKIE}=${value}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=${seconds}`;

function readCookie(request: Request): string | undefined {
  const all = (request.headers.get("Cookie") ?? "").split(";").map((part) => part.trim());
  return all.find((part) => part.startsWith(`${COOKIE}=`))?.slice(COOKIE.length + 1);
}

type SignInOutcome = "finished" | "expired" | "denied" | "github_failed" | "too_new" | "blocked";
const countSignIn = (outcome: SignInOutcome): void => count("sign_in", { "meh.outcome": outcome });

async function readBody(request: Request): Promise<string | undefined> {
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    for await (const chunk of request.body ?? []) {
      size += chunk.byteLength;
      if (size > LARGEST_BODY) return undefined;
      chunks.push(chunk);
    }
  } catch (error) {
    throw new RequestInterruptedError("The request's body ended early", { cause: error });
  }
  return Buffer.concat(chunks).toString("utf8");
}

export interface Dependencies {
  config: Config;
  database: Database;
  fetcher?: typeof fetch;
  now?: () => number;
}

export class IdentityService {
  readonly #config: Config;
  readonly #database: Database;
  readonly #accounts: Accounts;
  readonly #sign: SignAccessToken;
  readonly #fetcher: typeof fetch;
  readonly #now: () => number;
  readonly #gitHub: GitHubApp;
  readonly #routes: Record<Route, Handler>;

  private constructor({ config, database, fetcher = fetch, now = Date.now }: Dependencies, sign: SignAccessToken) {
    this.#config = config;
    this.#database = tracedDatabase(database);
    this.#accounts = new Accounts(this.#database, now);
    this.#sign = sign;
    this.#fetcher = fetcher;
    this.#now = now;
    this.#gitHub = {
      clientId: config.githubClientId,
      clientSecret: config.githubClientSecret,
      callbackUrl: `${config.publicUrl}/callback`,
    };
    this.#routes = {
      "GET /": async () => new Response(null, { status: 302, headers: { ...SECURITY_HEADERS, Location: "https://meh.tools/" } }),
      "GET /health": () => this.#checkHealth(),
      "GET /authorize": async (_, url) => this.#authorize(url),
      "GET /callback": (request, url) => this.#comeBack(request, url),
      "POST /token": (request) => this.#token(request),
      "POST /revoke": (request) => this.#revoke(request),
      "POST /admin/block": (request) => this.#setBlocked(request, true),
      "POST /admin/unblock": (request) => this.#setBlocked(request, false),
      "GET /cron/cleanup": (request) => this.#cleanUp(request),
    };
  }

  static async start(dependencies: Dependencies): Promise<IdentityService> {
    const { config, database } = dependencies;
    const sign = await accessTokenSigner(config.publicUrl, config.signingKey);
    await createSchema(tracedDatabase(database));
    log("info", "service_started");
    return new IdentityService(dependencies, sign);
  }

  async handle(request: Request): Promise<Response> {
    const url = new URL(request.url);
    const route = routeOf(request);
    if (route === UNKNOWN_ROUTE) return refused("not_found", 404);
    try {
      return await this.#routes[route](request, url);
    } catch (error) {
      console.error("request_failed", url.pathname, error);
      captureError("request_failed", error);
      if (OPENED_IN_A_BROWSER.includes(url.pathname)) return messagePage("Sign-in isn’t working", "Try again from meh in a minute.", 503);
      return refused("temporarily_unavailable", 503);
    }
  }

  async #checkHealth(): Promise<Response> {
    await checkConnection(this.#database);
    return json({ ok: true });
  }

  #authorize(url: URL): Response {
    const request = parseAuthorizeRequest(url.searchParams);
    if (!request) return messagePage("This link doesn’t work", "Start again in meh. If that doesn’t help, update meh.", 400);
    const state = randomSecret();
    const verifier = randomSecret();
    const pending: PendingSignIn = { request, state, verifier, endsMs: this.#now() + SIGN_IN_SECONDS * 1000 };
    const page = signInPage(new URL(request.resource).host, gitHubAuthorizeUrl(this.#gitHub, state, challengeOf(verifier), request.selectsAccount));
    page.headers.set("Set-Cookie", cookieOf(seal(pending, this.#config.serverSecret), SIGN_IN_SECONDS));
    return page;
  }

  async #comeBack(request: Request, url: URL): Promise<Response> {
    const cookie = readCookie(request);
    const pending = cookie ? (unseal(cookie, this.#config.serverSecret) as PendingSignIn | undefined) : undefined;
    const state = onlyValue(url.searchParams, "state");
    if (!pending || !state || !isEqual(state, pending.state) || pending.endsMs <= this.#now()) {
      countSignIn("expired");
      return startAgain();
    }
    const answer = await this.#finishSignIn(pending, url.searchParams);
    answer.headers.set("Set-Cookie", cookieOf("", 0));
    return answer;
  }

  async #finishSignIn({ request, verifier }: PendingSignIn, answer: URLSearchParams): Promise<Response> {
    const back = (values: Record<string, string>): Response => {
      const to = new URL(request.redirectUri);
      to.search = new URLSearchParams({ ...values, state: request.state, iss: this.#config.publicUrl }).toString();
      return redirect(to.toString(), cookieOf("", 0));
    };
    if (answer.get("error") === "access_denied") {
      countSignIn("denied");
      return back({ error: "access_denied" });
    }
    const code = onlyValue(answer, "code");
    if (!code) {
      countSignIn("expired");
      return startAgain();
    }
    let user: GitHubUser;
    try {
      user = await readGitHubUser(this.#gitHub, code, verifier, this.#fetcher);
    } catch (error) {
      if (!(error instanceof GitHubError)) throw error;
      console.error("github_failed", error.message);
      countSignIn("github_failed");
      if (error instanceof ExpectedRefusalError) log("info", "github_refused", { "meh.code": error.refusal });
      else captureError("github_failed", error);
      return messagePage("GitHub didn’t respond", "Try again from meh in a minute.", 502);
    }
    if (this.#now() - user.createdAtMs < YOUNGEST_GITHUB_ACCOUNT_MS) {
      countSignIn("too_new");
      return messagePage("Your GitHub account is too new", "You can sign in once it’s 7 days old.", 403);
    }
    const issued = await this.#accounts.issueCode(user, request);
    countSignIn(issued === "blocked" ? "blocked" : "finished");
    if (issued === "blocked") return messagePage("This account is blocked", `${user.login} can’t sign in here anymore. If that’s a mistake, email support@meh.tools.`, 403);
    return back({ code: issued.code });
  }

  async #token(request: Request): Promise<Response> {
    const body = await readBody(request);
    if (body === undefined) return refused("invalid_request", 413);
    const form = new URLSearchParams(body);
    if (onlyValue(form, "client_id") !== CLIENT_ID) return refused("invalid_client", 401);
    switch (onlyValue(form, "grant_type")) {
      case "authorization_code": {
        const code = onlyValue(form, "code");
        const verifier = onlyValue(form, "code_verifier");
        const redirectUri = onlyValue(form, "redirect_uri");
        const resource = onlyValue(form, "resource");
        if (!code || !verifier || !VERIFIER.test(verifier) || !redirectUri || !resource) return refused("invalid_request");
        return this.#answer(await this.#accounts.useCode(code, { redirectUri, resource, codeChallenge: challengeOf(verifier) }));
      }
      case "refresh_token": {
        const refreshToken = onlyValue(form, "refresh_token");
        const resource = onlyValue(form, "resource");
        if (!refreshToken || form.getAll("resource").length > 1) return refused("invalid_request");
        return this.#answer(await this.#accounts.renew(refreshToken, resource));
      }
      default:
        return refused("unsupported_grant_type");
    }
  }

  async #answer(granted: Granted | undefined): Promise<Response> {
    if (!granted) return refused("invalid_grant");
    const { account, resource, refreshToken } = granted;
    return json({
      access_token: await this.#sign(account, resource, this.#now()),
      token_type: "Bearer",
      expires_in: ACCESS_TOKEN_SECONDS,
      refresh_token: refreshToken,
      user: { id: account.id, name: account.login },
    });
  }

  async #revoke(request: Request): Promise<Response> {
    const body = await readBody(request);
    const token = onlyValue(new URLSearchParams(body ?? ""), "token");
    if (!token) return refused("invalid_request");
    await this.#accounts.revoke(token);
    return json({});
  }

  async #setBlocked(request: Request, isBlocked: boolean): Promise<Response> {
    if (!isBearer(request.headers.get("Authorization"), this.#config.adminSecret)) return refused("unauthorized", 401);
    const asked = parseModeration(await readBody(request));
    if (!asked || (isBlocked && !asked.reason)) return refused("invalid_request");
    const account = await this.#accounts.setBlocked(asked.account, isBlocked ? asked.reason : undefined);
    if (account) log("info", "account_moderated", { "meh.action": isBlocked ? "block" : "unblock" });
    return account ? json({ account: account.id, login: account.login, github_id: account.githubId, blocked: account.isBlocked }) : refused("not_found", 404);
  }

  async #cleanUp(request: Request): Promise<Response> {
    if (!isBearer(request.headers.get("Authorization"), this.#config.cronSecret)) return refused("unauthorized", 401);
    await monitorDaily("identity-cleanup", LONGEST_CLEANUP_MINUTES, () => this.#accounts.cleanUp());
    log("info", "cleanup_finished");
    return json({ ok: true });
  }
}

function parseModeration(body: string | undefined): { account: string; reason?: string } | undefined {
  try {
    const { account, reason } = JSON.parse(body ?? "") as Record<string, unknown>;
    if (typeof account !== "string" || !account) return undefined;
    return { account, reason: typeof reason === "string" ? reason.trim().slice(0, LONGEST_REASON) : undefined };
  } catch {
    return undefined;
  }
}
