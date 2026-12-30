import { OAuthProvider, type OAuthResourceContext } from "@cloudflare/workers-oauth-provider";
import { env as settings } from "cloudflare:workers";
import { accountOf, type Env, type Person } from "./env.ts";
import { message } from "./pages.ts";
import { authorize, board, boardData, comeBack, guests, home, join, leave, signOutPage, viewSignIn } from "./sign_in.ts";
import { repositoryName } from "./text.ts";
import { serveTools } from "./tools.ts";
import { receiveWebhook } from "./webhook.ts";

export { Account } from "./account.ts";
export { Board } from "./board.ts";

const HOUR = 60 * 60;
const DAY = 24 * HOUR;
const publicUrl = new URL((settings as unknown as Env).PUBLIC_URL).origin;

const tools = {
  async fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    const { props: person, auth } = ctx as OAuthResourceContext<Person>;
    if (!(await accountOf(env, person.id).isSignedIn(person.generation))) {
      const token = await env.OAUTH_PROVIDER.unwrapToken(auth.token);
      if (token) await env.OAUTH_PROVIDER.revokeGrant(token.grantId, token.userId);
      return new Response(null, {
        status: 401,
        headers: {
          "WWW-Authenticate": `Bearer realm="OAuth", resource_metadata="${publicUrl}/.well-known/oauth-protected-resource/mcp", error="invalid_token", error_description="This sign-in ended"`,
        },
      });
    }
    const { success } = await env.CALLERS.limit({ key: String(person.id) });
    if (!success) return new Response("Too many requests", { status: 429, headers: { "Retry-After": "60" } });
    return serveTools(request, env, person);
  },
};

const pages = {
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
};

const provider = new OAuthProvider<Env>({
  apiRoute: "/mcp",
  apiHandler: tools,
  defaultHandler: pages,
  authorizeEndpoint: "/authorize",
  tokenEndpoint: "/token",
  clientRegistrationEndpoint: "/register",
  resourceMetadata: {
    resource: `${publicUrl}/mcp`,
    authorization_servers: [publicUrl],
    resource_name: "gboards",
  },
  clientIdMetadataDocumentEnabled: true,
  accessTokenTTL: HOUR,
  refreshTokenIdleTTL: 30 * DAY,
});

export default {
  async fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    if (new URL(request.url).origin !== publicUrl) return new Response("Wrong address", { status: 421 });
    const { pathname } = new URL(request.url);
    if (pathname === "/webhook" && request.method === "POST") return receiveWebhook(request, env);
    if (pathname !== "/mcp") {
      const { success } = await (pathname === "/register" ? env.REGISTRATIONS : pathname.endsWith("/board.json") ? env.VIEWERS : env.STRANGERS).limit({ key: request.headers.get("CF-Connecting-IP") ?? "unknown" });
      if (!success) return new Response("Too many requests", { status: 429, headers: { "Retry-After": "60" } });
    }
    return provider.fetch(request, env, ctx);
  },
  async scheduled(_event: ScheduledController, env: Env): Promise<void> {
    await provider.purgeExpiredData(env);
  },
} satisfies ExportedHandler<Env>;
