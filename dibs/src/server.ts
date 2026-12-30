import { OAuthProvider, type OAuthResourceContext } from "@cloudflare/workers-oauth-provider";
import { API, serveApi } from "./api.ts";
import type { Env, Person } from "./env.ts";
import type { Limit } from "./host.ts";
import { withKnownApps } from "./known_apps.ts";
import { message } from "./pages.ts";
import { authorize, board, boardData, comeBack, deleteMessage, guests, home, join, leave, messages, removeApp, signOutPage, viewSignIn } from "./sign_in.ts";
import { networkOf, repositoryName } from "./text.ts";
import { serveTools } from "./tools.ts";
import { receiveWebhook } from "./webhook.ts";

const HOUR = 60 * 60;
const DAY = 24 * HOUR;
const LARGEST_REGISTRATION = 4_000;
const PURGE_MS = 20_000;
const PURGE_CURSOR = "purge_cursor";

export interface Server {
  fetch(request: Request, env: Env, ctx: ExecutionContext, visitor: string): Promise<Response>;
  purgeExpired(env: Env, until?: number): Promise<void>;
}

const forApps = (publicUrl: string) => ({
  async fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    const { props: person, auth } = ctx as OAuthResourceContext<Person>;
    if (!(await env.accountOf(person.id).isSignedIn(person.generation))) {
      const token = await env.OAUTH_PROVIDER.unwrapToken(auth.token);
      if (token) await env.OAUTH_PROVIDER.revokeGrant(token.grantId, token.userId);
      return new Response(null, {
        status: 401,
        headers: {
          "WWW-Authenticate": `Bearer realm="OAuth", resource_metadata="${publicUrl}/.well-known/oauth-protected-resource/mcp", error="invalid_token", error_description="This sign-in ended"`,
        },
      });
    }
    if (!(await env.isWithinLimit("callers", String(person.id)))) return tooMany("callers");
    return new URL(request.url).pathname.startsWith(API) ? serveApi(request, env, person) : serveTools(request, env, person);
  },
});

const pages = (publicUrl: string) => ({
  async fetch(request: Request, env: Env): Promise<Response> {
    const { pathname } = new URL(request.url);
    if (pathname === "/authorize") return authorize(request, env);
    if (pathname === "/callback" && request.method === "GET") return comeBack(request, env);
    if (pathname === "/sign-out") return signOutPage(request, env);
    if (pathname === "/" && request.method === "GET") return home(request, env);
    if (pathname === "/sign-in" && request.method === "GET") return viewSignIn(request, env);
    if (pathname === "/apps" && request.method === "POST") return removeApp(request, env);
    if (pathname === "/leave" && request.method === "POST") return leave(request, env);
    const [, name, part] = /^\/([^/]+\/[^/]+)(?:\/(board\.json|guests|join|delete|messages))?$/.exec(pathname) ?? [];
    if (name && repositoryName(name) === name) {
      if (part === "guests") return guests(request, env, name);
      if (part === "delete") return request.method === "POST" ? deleteMessage(request, env, name) : Response.redirect(`${publicUrl}/${name}`, 303);
      if (part === "join") return request.method === "POST" ? join(request, env, name) : Response.redirect(`${publicUrl}/${name}`, 303);
      if (request.method === "GET" && part === "messages") return messages(request, env, name);
      if (request.method === "GET") return part ? boardData(request, env, name) : board(request, env, name);
    }
    return message("Nothing here", "This page doesn't exist.", 404);
  },
});

export function createServer(address: string, { readsClientDocuments }: { readsClientDocuments: boolean }): Server {
  const publicUrl = new URL(address).origin;
  const provider = new OAuthProvider<Env>({
    apiRoute: "/mcp",
    apiHandler: forApps(publicUrl),
    defaultHandler: pages(publicUrl),
    authorizeEndpoint: "/authorize",
    tokenEndpoint: "/token",
    clientRegistrationEndpoint: "/register",
    resourceMetadata: {
      resource: `${publicUrl}/mcp`,
      authorization_servers: [publicUrl],
      resource_name: "dibs",
    },
    clientIdMetadataDocumentEnabled: readsClientDocuments,
    accessTokenTTL: HOUR,
    refreshTokenIdleTTL: 30 * DAY,
    clientRegistrationCallback({ clientMetadata }) {
      const size = JSON.stringify(clientMetadata).length;
      if (size <= LARGEST_REGISTRATION) return undefined;
      console.warn("registration_refused", size);
      return { description: `The app's details have to fit in ${LARGEST_REGISTRATION} characters` };
    },
  });
  return {
    async fetch(request, env, ctx, visitor) {
      const { origin, pathname } = new URL(request.url);
      if (origin !== publicUrl) return new Response("Wrong address", { status: 421 });
      if (pathname === "/webhook" && request.method === "POST") return receiveWebhook(request, env);
      if (env.CLOSED === "1") return new Response("dibs is closed for now. Carry on without it.", { status: 503, headers: { "Retry-After": "3600" } });
      const limit = limitOf(pathname);
      if (!(await env.isWithinLimit(limit, networkOf(visitor)))) return tooMany(limit);
      return provider.fetch(request, knowingApps(env), ctx);
    },
    async purgeExpired(env, until = Date.now() + PURGE_MS) {
      let cursor = (await env.OAUTH_KV.get(PURGE_CURSOR)) ?? undefined;
      if (cursor) await env.OAUTH_KV.delete(PURGE_CURSOR);
      do cursor = (await provider.purgeExpiredData(knowingApps(env), cursor ? { cursor } : {})).cursor;
      while (cursor && Date.now() < until);
      if (!cursor) return;
      console.warn("cleanup_unfinished", "sign-ins");
      await env.OAUTH_KV.put(PURGE_CURSOR, cursor);
    },
  };
}

const knowingApps = (env: Env): Env => ({ ...env, OAUTH_KV: withKnownApps(env.OAUTH_KV) });

const isForApps = (pathname: string) => pathname === "/mcp" || pathname.startsWith("/mcp/");
const limitOf = (pathname: string): Limit =>
  isForApps(pathname) ? "networks" : pathname === "/register" ? "registrations" : pathname.endsWith("/board.json") ? "viewers" : "strangers";

function tooMany(limit: Limit): Response {
  console.warn("too_many_requests", limit);
  return new Response("Too many requests", { status: 429, headers: { "Retry-After": "60" } });
}
