import {
  AuthorizationError,
  type AuthRequest,
  authorizationErrorRedirect,
  CimdFetchError,
} from "@cloudflare/workers-oauth-provider";
import { type Refusal, STATUS_OF_REFUSAL } from "./access.ts";
import { type Session, SESSION_MS } from "./account.ts";
import { credentials, type Env, installUrl, isBlockedAccount, type Person } from "./env.ts";
import { authorizeUrl, base64url, GitHubUnavailable, identify, type Repository, SignInExpired } from "./github.ts";
import { isKnownApp } from "./known_apps.ts";
import { landingPage } from "./landing.ts";
import { askToSignOut, boardPage, consentPage, guestsPage, homePage, invitationPage, message, messagesPage, missingPage, welcomePage } from "./pages.ts";
import { listProjects } from "./projects.ts";
import { oneLine, sha256 } from "./text.ts";

const STATE_COOKIE = "__Host-github-state";
const SESSION_COOKIE = "__Host-dibs";
const PAGE_STATE = "page.";
const SIGN_OUT_STATE = "signout.";
const TEN_MINUTES = 600;
const MOST_APPS = 50;
const LONGEST_PLACE = 60;

class Blocked extends Error {}
const RETURN_PATH = /^\/[A-Za-z0-9][A-Za-z0-9_-]*\/[A-Za-z0-9._-]+(?:\/guests)?$/;

const callback = (env: Env) => new URL("/callback", env.PUBLIC_URL).toString();
const toolsUrl = (env: Env) => new URL("/mcp", env.PUBLIC_URL).toString();

export async function authorize(request: Request, env: Env): Promise<Response> {
  try {
    if (request.method === "GET") {
      const asked = await env.OAUTH_PROVIDER.parseAuthRequest(request);
      const details = await env.OAUTH_PROVIDER.describeConsent(asked);
      const consent = await env.OAUTH_PROVIDER.beginConsent(asked);
      return consentPage(details, consent.handle, consent.headers);
    }
    if (request.method !== "POST") return new Response(null, { status: 405, headers: { Allow: "GET, POST" } });
    const form = await request.formData();
    const handle = String(form.get("handle"));
    if (form.get("decision") !== "approve")
      return redirect((await env.OAUTH_PROVIDER.denyConsent(request, handle)).headers);
    const approved = await env.OAUTH_PROVIDER.approveConsent(request, handle);
    const verifier = randomToken();
    const { state, headers } = await env.OAUTH_PROVIDER.beginUpstream(approved.request, {
      data: { verifier },
      headers: approved.headers,
    });
    return redirect(headers, authorizeUrl(env.GITHUB_CLIENT_ID, callback(env), state, await challenge(verifier)));
  } catch (error) {
    return explain(error);
  }
}

export async function comeBack(request: Request, env: Env): Promise<Response> {
  const answer = new URL(request.url).searchParams;
  if (answer.get("state")?.startsWith(PAGE_STATE)) return finishPageSignIn(request, env, answer);
  if (answer.get("state")?.startsWith(SIGN_OUT_STATE)) return finishSignOut(request, env, answer);
  try {
    const resumed = await env.OAUTH_PROVIDER.finishUpstream<{ verifier: string }>(request);
    const code = answer.get("code");
    if (answer.has("error") || !code) return redirect(resumed.headers, denied(resumed.request));
    const person = await signIn(env, code, resumed.data.verifier);
    if (!person) return signedOutMeanwhile(resumed.headers);
    const { redirectTo } = await env.OAUTH_PROVIDER.completeAuthorization({
      request: resumed.request,
      userId: String(person.id),
      metadata: { place: placeOf(resumed.request.redirectUri) },
      scope: [],
      props: person,
      revokeExistingGrants: !isKnownApp(resumed.request.clientId),
    });
    return redirect(resumed.headers, redirectTo);
  } catch (error) {
    return explain(error);
  }
}

export async function home(request: Request, env: Env): Promise<Response> {
  const session = await sessionOf(request, env);
  if (!session) return welcome(request, env);
  return homePage({
    login: session.login,
    ...(await listProjects(env, session.person.id)),
    installUrl: installUrl(env),
    toolsUrl: toolsUrl(env),
    ...(await appsOf(env, session.person.id)),
    contactUrl: env.CONTACT_URL,
  });
}

async function appsOf(env: Env, person: number) {
  const { items, cursor } = await env.OAUTH_PROVIDER.listUserGrants(String(person), { limit: MOST_APPS });
  const apps = await Promise.all(
    items.map(async ({ id, clientId, createdAt, metadata }) => {
      const app = await env.OAUTH_PROVIDER.lookupClient(clientId).catch(() => null);
      const place = isKnownApp(clientId) ? undefined : ((metadata as { place?: string } | undefined)?.place ?? "somewhere unknown");
      return { id, name: oneLine(app?.clientName ?? "", 40) || "An app without a name", since: createdAt * 1000, place };
    }),
  );
  return { apps, hasMoreApps: cursor !== undefined };
}

function placeOf(redirectUri: string): string {
  if (!URL.canParse(redirectUri)) return "somewhere unknown";
  const { protocol, hostname, host } = new URL(redirectUri);
  if (/^(?:localhost|127\.\d+\.\d+\.\d+|\[::1\])$/.test(hostname)) return "on this computer";
  const place = host || protocol;
  return `at ${place.length > LONGEST_PLACE ? `…${place.slice(-LONGEST_PLACE)}` : place}`;
}

export async function removeApp(request: Request, env: Env): Promise<Response> {
  if (!isFromHere(request, env)) return notFromHere();
  const session = await sessionOf(request, env);
  const id = String((await request.formData()).get("id") ?? "");
  if (session && /^[A-Za-z0-9_-]{1,100}$/.test(id)) await env.OAUTH_PROVIDER.revokeGrant(id, String(session.person.id));
  return redirect(new Headers(), "/", 303);
}

export async function deleteMessage(request: Request, env: Env, name: string): Promise<Response> {
  if (!isFromHere(request, env)) return notFromHere();
  const visit = await visitOf(request, env, name);
  const form = await request.formData();
  const id = Number(form.get("message"));
  if (visit && !("refused" in visit.found) && Number.isSafeInteger(id)) await env.boardOf(visit.found.id).deleteMessage(visit.session.person.id, id);
  return redirect(new Headers(), form.has("list") ? `/${name}/messages` : `/${name}`, 303);
}

export async function messages(request: Request, env: Env, name: string): Promise<Response> {
  const visit = await visitOf(request, env, name);
  if (!visit) return welcome(request, env, `/${name}`);
  const { session, found } = visit;
  if ("refused" in found) return refuse(env, session.login, name, found.refused);
  const asked = new URL(request.url).searchParams;
  const numbered = (part: string) => (/^\d{1,12}$/.test(asked.get(part) ?? "") ? Number(asked.get(part)) : undefined);
  const thread = numbered("thread");
  const answer = await env.boardOf(found.id).messages(session.person.id, thread, numbered("before"));
  return "refused" in answer ? refuse(env, session.login, name, answer.refused) : messagesPage(answer, thread);
}

export async function board(request: Request, env: Env, name: string): Promise<Response> {
  const visit = await visitOf(request, env, name);
  if (!visit) return welcome(request, env, `/${name}`);
  const { session, found } = visit;
  if ("refused" in found) return refuse(env, session.login, name, found.refused);
  const answer = await env.boardOf(found.id).view(session.person.id);
  const invitation = "refused" in answer && answer.refused === "not_accepted" ? await env.boardOf(found.id).invitation(session.person.id) : undefined;
  if (invitation) return invitationPage(session.login, invitation);
  if ("refused" in answer) return refuse(env, session.login, name, answer.refused);
  await env.accountOf(session.person.id).useRepository(found.id, answer.view.repository);
  return boardPage(answer.view);
}

export async function boardData(request: Request, env: Env, name: string): Promise<Response> {
  const headers: Record<string, string> = { "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff", "Cross-Origin-Resource-Policy": "same-origin" };
  const refused = (status: number) => new Response(null, { status, headers });
  const visit = await visitOf(request, env, name);
  if (!visit) return refused(401);
  const { session, found } = visit;
  const answer = "refused" in found ? found : await env.boardOf(found.id).view(session.person.id);
  if ("refused" in answer) return refused(STATUS_OF_REFUSAL[answer.refused]);
  const text = JSON.stringify(answer.view);
  const version = `"${await sha256(text)}"`;
  const isKnown = request.headers.get("If-None-Match")?.replace(/^W\//, "") === version;
  return new Response(isKnown ? null : text, { status: isKnown ? 304 : 200, headers: { ...headers, ETag: version, "Content-Type": "application/json" } });
}

export async function guests(request: Request, env: Env, name: string): Promise<Response> {
  if (request.method !== "GET" && request.method !== "POST") return new Response(null, { status: 405, headers: { Allow: "GET, POST" } });
  const here = `/${name}/guests`;
  if (request.method === "POST" && !isFromHere(request, env)) return notFromHere();
  const visit = await visitOf(request, env, name);
  if (!visit?.session.isFresh) return request.method === "GET" ? goToGitHub(env, PAGE_STATE, here) : redirect(new Headers(), here, 303);
  const { session, found } = visit;
  if ("refused" in found) return refuse(env, session.login, name, found.refused);
  const board = env.boardOf(found.id);
  const person = session.person.id;
  let notice = "";
  let isDone = false;
  if (request.method === "POST") {
    const form = await request.formData();
    const isBlocking = form.has("block") || form.has("person");
    const known = Number(form.get("person"));
    const adding = String(form.get(isBlocking ? "block" : "add") ?? "").trim().replace(/^@/, "");
    if (form.has("remove") || form.has("unblock")) {
      const id = Number(form.get("remove") ?? form.get("unblock"));
      isDone = Number.isSafeInteger(id) && (form.has("remove") ? (await board.removeGuest(person, id)) === "removed" : (await board.unblock(person, id)) === "unblocked");
    } else if (form.has("person") ? !Number.isSafeInteger(known) : !/^[A-Za-z0-9](?:[A-Za-z0-9_-]{0,99})$/.test(adding)) {
      notice = "That isn't a GitHub name.";
    } else {
      try {
        const outcome = await (isBlocking ? board.block(person, form.has("person") ? known : adding) : board.addGuest(person, adding));
        isDone = outcome === "added" || outcome === "blocked";
        if (outcome === "unknown_user") notice = adding ? `GitHub has no person called ${adding}.${isBlocking ? " If they're in the list of who was here, choose them there." : ""}` : "They're gone from this board already.";
        if (outcome === "too_many") notice = "There are too many guests already. Remove one first.";
        if (outcome === "is_blocked") notice = `${adding} is blocked here. Someone who administers the repository can change that.`;
        if (outcome === "is_admin") notice = `${adding || "This person"} administers the repository, so they can't be blocked.`;
        if (outcome === "unavailable") notice = "GitHub isn't answering. Try again in a minute.";
      } catch {
        notice = "GitHub isn't answering. Try again in a minute.";
      }
    }
    if (isDone) return redirect(new Headers(), here, 303);
  }
  const known = await board.guests(person);
  if (known) return guestsPage(known.repository, new URL(`/${known.repository}`, env.PUBLIC_URL).toString(), known.login, known.guests, known.blocking, notice);
  const access = await board.peek(person);
  if ("refused" in access) return refuse(env, session.login, name, access.refused);
  return message("Only people who can push invite others", `You're a guest of ${name} yourself.`, 403);
}

export async function join(request: Request, env: Env, name: string): Promise<Response> {
  if (!isFromHere(request, env)) return notFromHere();
  const visit = await visitOf(request, env, name);
  if (visit && !("refused" in visit.found)) await env.boardOf(visit.found.id).acceptInvitation(visit.session.person.id);
  return redirect(new Headers(), `/${name}`, 303);
}

export function viewSignIn(request: Request, env: Env): Promise<Response> {
  const to = new URL(request.url).searchParams.get("to") ?? "/";
  return goToGitHub(env, PAGE_STATE, RETURN_PATH.test(to) ? to : "/");
}

export async function leave(request: Request, env: Env): Promise<Response> {
  if (!isFromHere(request, env)) return notFromHere();
  await closeSession(request, env);
  return redirect(new Headers({ "Set-Cookie": setCookie(SESSION_COOKIE, "", 0) }), "/", 303);
}

async function visitOf(request: Request, env: Env, name: string) {
  const token = cookie(request, SESSION_COOKIE);
  const owner = ownerOf(token);
  const visit = token && owner ? await env.accountOf(owner).sessionAt(token, name) : undefined;
  if (!visit) return undefined;
  const found: Repository | { refused: Refusal | "too_often" } =
    visit.found === "unavailable" ? { refused: "github_unavailable" } : visit.found === "too_often" ? { refused: "too_often" } : (visit.found ?? { refused: "not_installed" });
  return { session: visit.session, found };
}

function refuse(env: Env, login: string, name: string, reason: Refusal | "too_often"): Response {
  if (reason === "too_often") return message("That was a bit fast", "Try again in a minute.", 429);
  if (reason === "github_unavailable")
    return message("The board can't open right now", "GitHub isn't answering, so the board can't check who you are. Try again in a minute.", 503);
  return missingPage(login, name, installUrl(env));
}

function welcome(request: Request, env: Env, to?: string): Response {
  const headers = cookie(request, SESSION_COOKIE) ? new Headers({ "Set-Cookie": setCookie(SESSION_COOKIE, "", 0) }) : new Headers();
  return to ? welcomePage(toolsUrl(env), to, headers) : landingPage(toolsUrl(env), headers, env.CONTACT_URL);
}

async function sessionOf(request: Request, env: Env): Promise<Session | undefined> {
  const token = cookie(request, SESSION_COOKIE);
  const owner = ownerOf(token);
  return token && owner ? env.accountOf(owner).session(token) : undefined;
}

async function closeSession(request: Request, env: Env) {
  const token = cookie(request, SESSION_COOKIE);
  const owner = ownerOf(token);
  if (token && owner) await env.accountOf(owner).closeSession(token);
}

const ownerOf = (token = "") => Number(/^([1-9]\d{0,14})\.[0-9a-f-]{72}$/.exec(token)?.[1] ?? 0);
const isFromHere = (request: Request, env: Env) => request.headers.get("Origin") === new URL(env.PUBLIC_URL).origin;
const notFromHere = () => message("That didn't come from this page", "Open the page again and retry.", 403);

async function goToGitHub(env: Env, purpose: string, to = "/"): Promise<Response> {
  const state = purpose + randomToken();
  const verifier = randomToken();
  const headers = new Headers({ "Set-Cookie": setCookie(STATE_COOKIE, `${state}~${verifier}~${to}`, TEN_MINUTES) });
  return redirect(headers, authorizeUrl(env.GITHUB_CLIENT_ID, callback(env), state, await challenge(verifier)));
}

async function finishPageSignIn(request: Request, env: Env, answer: URLSearchParams): Promise<Response> {
  const headers = new Headers({ "Set-Cookie": setCookie(STATE_COOKIE, "", 0) });
  const started = startedBy(request, answer);
  if (!started) return message("Start again", "This sign-in expired, or began in another browser. Open the page again.", 400, headers);
  const code = answer.get("code");
  if (!code) return message("Not signed in", "GitHub didn't sign you in. Open the page to try again.", 403, headers);
  try {
    const person = await signIn(env, code, started.verifier);
    const token = person && (await env.accountOf(person.id).openSession(person.generation));
    if (!token) return signedOutMeanwhile(headers);
    await closeSession(request, env);
    headers.append("Set-Cookie", setCookie(SESSION_COOKIE, token, SESSION_MS / 1000));
    return redirect(headers, RETURN_PATH.test(started.to) ? started.to : "/", 303);
  } catch (error) {
    return explain(error);
  }
}

export async function signOutPage(request: Request, env: Env): Promise<Response> {
  if (request.method === "GET") return askToSignOut();
  if (request.method !== "POST") return new Response(null, { status: 405, headers: { Allow: "GET, POST" } });
  if (!isFromHere(request, env)) return notFromHere();
  return goToGitHub(env, SIGN_OUT_STATE);
}

async function finishSignOut(request: Request, env: Env, answer: URLSearchParams): Promise<Response> {
  const headers = new Headers({ "Set-Cookie": setCookie(STATE_COOKIE, "", 0) });
  const started = startedBy(request, answer);
  const code = answer.get("code");
  if (!started || !code) return message("You're still signed in", "GitHub didn't confirm who you are. Open the page again.", 400, headers);
  try {
    const { user } = await identify(credentials(env), callback(env), code, started.verifier);
    await env.accountOf(user.id).signOut();
    return message("You're signed out", `Every app and browser that used dibs as ${user.login} has to sign in again.`, 200, headers);
  } catch (error) {
    return explain(error);
  }
}

function startedBy(request: Request, answer: URLSearchParams): { verifier: string; to: string } | undefined {
  const [state, verifier, to = "/"] = cookie(request, STATE_COOKIE)?.split("~") ?? [];
  return state && verifier && state === answer.get("state") ? { verifier, to } : undefined;
}

async function signIn(env: Env, code: string, verifier: string): Promise<Person | undefined> {
  const startedAt = Date.now();
  const { user, listing } = await identify(credentials(env), callback(env), code, verifier);
  if (isBlockedAccount(env, user.id)) throw new Blocked();
  return env.accountOf(user.id).signIn(user, listing, startedAt);
}

const signedOutMeanwhile = (headers: Headers) => message("Start again", "You signed out everywhere just now.", 400, headers);

function explain(error: unknown): Response {
  if (error instanceof AuthorizationError)
    return error.redirectTo
      ? redirect(new Headers(), error.redirectTo)
      : message("This sign-in can't go on", `${error.description}. Start again from your app.`, 400);
  if (error instanceof CimdFetchError)
    return message("This app couldn't be checked", "The page that says who it is can't be read. Try again from your app.", 400);
  if (error instanceof Blocked) return message("This account can't use dibs", "Whoever runs this server blocked it.", 403);
  if (error instanceof SignInExpired) return message("Start again", "GitHub's answer expired. Start again from your app.", 400);
  if (error instanceof GitHubUnavailable) {
    console.error("github_unavailable", error.message);
    return message("GitHub isn't answering", "Try again in a minute.", 503);
  }
  throw error;
}

const denied = (asked: AuthRequest) => authorizationErrorRedirect(asked, "access_denied");

function redirect(headers: Headers, to?: string, status = 302): Response {
  if (to) headers.set("Location", to);
  headers.set("Cache-Control", "no-store");
  headers.set("Referrer-Policy", "no-referrer");
  return new Response(null, { status, headers });
}

const randomToken = () => base64url(crypto.getRandomValues(new Uint8Array(32)));

async function challenge(verifier: string): Promise<string> {
  return base64url(new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier))));
}

function cookie(request: Request, name: string): string | undefined {
  const cookies = (request.headers.get("Cookie") ?? "").split(";").map((part) => part.trim());
  return cookies.find((part) => part.startsWith(`${name}=`))?.slice(name.length + 1) || undefined;
}

const setCookie = (name: string, value: string, seconds: number) =>
  `${name}=${value}; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=${seconds}`;
