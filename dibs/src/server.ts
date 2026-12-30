import { OAuthProvider, type OAuthResourceContext } from "@cloudflare/workers-oauth-provider";
import { API, serveApi } from "./api.ts";
import type { Env, Person } from "./env.ts";
import { withKnownApps } from "./known_apps.ts";
import { message } from "./pages.ts";
import { authorize, board, boardData, comeBack, guests, home, join, leave, signOutPage, viewSignIn } from "./sign_in.ts";
import { repositoryName } from "./text.ts";
import { serveTools } from "./tools.ts";
import { receiveWebhook } from "./webhook.ts";

const HOUR = 60 * 60;
const DAY = 24 * HOUR;

export interface Server {
  fetch(request: Request, env: Env, ctx: ExecutionContext, visitor: string): Promise<Response>;
  purgeExpired(env: Env): Promise<void>;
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
    if (!(await env.isWithinLimit("callers", String(person.id)))) return new Response("Too many requests", { status: 429, headers: { "Retry-After": "60" } });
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
    if (pathname === "/leave" && request.method === "POST") return leave(request, env);
    const [, name, part] = /^\/([^/]+\/[^/]+)(?:\/(board\.json|guests|join))?$/.exec(pathname) ?? [];
    if (name && repositoryName(name) === name) {
      if (part === "guests") return guests(request, env, name);
      if (part === "join") return request.method === "POST" ? join(request, env, name) : Response.redirect(`${publicUrl}/${name}`, 303);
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
  });
  return {
    async fetch(request, env, ctx, visitor) {
      const { origin, pathname } = new URL(request.url);
      if (origin !== publicUrl) return new Response("Wrong address", { status: 421 });
      if (pathname === "/webhook" && request.method === "POST") return receiveWebhook(request, env);
      if (pathname !== "/mcp" && !pathname.startsWith("/mcp/") && !(await env.isWithinLimit(limitOf(pathname), visitor)))
        return new Response("Too many requests", { status: 429, headers: { "Retry-After": "60" } });
      return provider.fetch(request, knowingApps(env), ctx);
    },
    async purgeExpired(env) {
      await provider.purgeExpiredData(knowingApps(env));
    },
  };
}

const knowingApps = (env: Env): Env => ({ ...env, OAUTH_KV: withKnownApps(env.OAUTH_KV) });

const limitOf = (pathname: string) => (pathname === "/register" ? "registrations" : pathname.endsWith("/board.json") ? "viewers" : "strangers");
