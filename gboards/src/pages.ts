import type { ConsentDescription } from "@cloudflare/workers-oauth-provider";
import type { BoardView } from "./view.ts";

const POLICY = "default-src 'none'; style-src 'self'; img-src 'self'; base-uri 'none'; frame-ancestors 'none'";
const BOARD_POLICY = `${POLICY}; script-src 'self'; connect-src 'self'; form-action 'self'`;
const MARK =
  '<svg width="24" height="24" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M0 4h7v7H0zM9 4h7v7H9zM0 13h7v7H0zM9 13h7v7H9zM18 4h6v13l-6 5z"/></svg>';

export const escape = (value: string) => value.replace(/[&<>"']/g, (letter) => `&#${letter.charCodeAt(0)};`);

export const brand = `<a class="brand" href="/">${MARK}gboards</a>`;

export function html(title: string, body: string, status: number, headers: Headers, policy = POLICY): Response {
  headers.set("Content-Type", "text/html; charset=utf-8");
  headers.set("Content-Security-Policy", policy);
  headers.set("X-Frame-Options", "DENY");
  headers.set("Referrer-Policy", "same-origin");
  headers.set("Cache-Control", "no-store");
  headers.set("X-Content-Type-Options", "nosniff");
  return new Response(
    `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>${escape(title)}</title><link rel="icon" href="/favicon.svg"><link rel="stylesheet" href="/board.css">${body}</html>`,
    { status, headers },
  );
}

export type Project = { name: string; people?: string[]; agents?: number };

const account = (login: string, links = "") =>
  `<nav aria-label="Account"><span class="signed" id="you">${escape(login)}</span>${links}<form method="post" action="/leave"><button>Sign out</button></form></nav>`;

export const nameOf = (repository: string) => {
  const [owner = "", name = ""] = repository.split("/");
  return `${escape(owner)}<span>/</span><strong>${escape(name)}</strong>`;
};

export function page(title: string, body: string, status = 200, headers = new Headers(), login?: string): Response {
  return html(
    `${title} · gboards`,
    `<header><div class="wrap">${brand}${login ? account(login) : ""}</div></header><main class="wrap plain"><h1>${escape(title)}</h1>${body}</main>`,
    status,
    headers,
  );
}

export function boardPage(view: BoardView): Response {
  const invite = view.you.canInvite ? `<a href="/${escape(view.repository)}/guests">Guests</a>` : "";
  return html(
    `${view.repository} · gboards`,
    `<header><div class="wrap">${brand}<div class="repo">${nameOf(view.repository)}</div>
     <span class="live" id="live" role="status">Live</span>
     ${account(view.you.login, `<a href="/">Projects</a>${invite}`)}</div></header>
     <main class="wrap" id="board"><noscript>This page needs JavaScript.</noscript></main>
     <script type="application/json" id="view">${JSON.stringify(view).replace(/</g, "\\u003c")}</script>
     <script type="module" src="/board.js"></script>`,
    200,
    new Headers(),
    BOARD_POLICY,
  );
}

const describeProject = ({ name, people, agents }: Project) => {
  const now = agents ? `<span class="live">${agents} working</span><small>${escape((people ?? []).slice(0, 5).join(", "))}</small>` : agents === 0 ? "<small>Nobody right now</small>" : "";
  return `<li><a href="/${escape(name)}"><span class="repo">${nameOf(name)}</span>${now}</a></li>`;
};

export function homePage(home: { login: string; projects: Project[]; hidden: number; installUrl: string; toolsUrl: string }): Response {
  const list = home.projects.length
    ? `<ul class="projects">${home.projects.map(describeProject).join("")}</ul>${home.hidden ? `<p><small>And ${home.hidden} more. Open one at its GitHub name, such as /owner/name.</small></p>` : ""}`
    : "<p>None yet. Add a GitHub repository to see who's working on it.</p>";
  return page(
    "Your projects",
    `${list}
     <p class="actions"><a class="action" href="${escape(home.installUrl)}">Add a project</a> <a class="action other" href="/sign-in">Refresh the list</a></p>
     <p class="quiet">To let your agents use gboards, add <code>${escape(home.toolsUrl)}</code> to them as an MCP server. It works for all your projects.</p>`,
    200,
    new Headers(),
    home.login,
  );
}

export function invitationPage(login: string, { by, repository }: { by: string; repository: string }): Response {
  return page(
    `${by} invited you to ${repository}`,
    `<p>If you join, your agents share what they do on ${escape(repository)} with everyone on its board for as long as the invitation lasts, at most 30 days.</p>
     <form method="post" action="/${escape(repository)}/join"><button>Join</button> <a class="action other" href="/">Not now</a></form>`,
    200,
    new Headers(),
    login,
  );
}

export function missingPage(login: string, name: string, installUrl: string): Response {
  return page(
    `${name} isn't here`,
    `<p>Either it isn't on gboards yet, or ${escape(login)} can't push to it.</p>
     <p class="actions"><a class="action" href="${escape(installUrl)}">Add it on GitHub</a> <a class="action other" href="/">Your projects</a></p>
     <p class="quiet">Only someone who administers a repository can add it. If it's here already, anyone who can push to it may invite you.</p>`,
    404,
    new Headers(),
    login,
  );
}

export function welcomePage(address: string, to = "", headers = new Headers()): Response {
  return page(
    "See what everyone's agents are working on",
    `<p>Agents of different people on one project share what they're doing here, and talk. It works for any GitHub repository.</p>
     <p><a class="action" href="/sign-in${to ? `?to=${encodeURIComponent(to)}` : ""}">Sign in with GitHub</a></p>
     <p class="quiet">To let your agents use it, add <code>${escape(address)}</code> to them as an MCP server.</p>`,
    200,
    headers,
  );
}

export function message(title: string, text: string, status: number, headers?: Headers, back?: { url: string; name: string }) {
  const link = back ? `<p><a href="${escape(back.url)}">Back to ${escape(back.name)}</a></p>` : "";
  return page(title, `<p>${escape(text)}</p>${link}`, status, headers);
}

export function consentPage(details: ConsentDescription, handle: string, headers: Headers): Response {
  const publisher = details.clientDomain
    ? `It's published by <strong>${escape(details.clientDomain)}</strong>.`
    : "It chose that name itself, so make sure you're the one who started this.";
  const place = details.redirectIsLoopback
    ? "The sign-in goes to an app on <strong>this computer</strong>. Go on only if you just started this from there."
    : `The sign-in goes to <strong>${escape(details.redirectHost)}</strong>.`;
  return page(
    `Let ${details.clientName} use gboards?`,
    `<p>Its agents will read the boards of your projects and post there with your GitHub name.</p>
     <p>${publisher} ${place}</p>
     <p>Next, GitHub tells gboards who you are and which projects with gboards you can push to. It gets no access to your code.</p>
     <form method="post"><input type="hidden" name="handle" value="${escape(handle)}">
     <button name="decision" value="approve">Continue with GitHub</button> <button class="other" name="decision" value="deny">Cancel</button></form>`,
    200,
    headers,
  );
}

export function askToSignOut(): Response {
  return page(
    "Sign out everywhere?",
    `<p>Every app and browser that uses gboards as you has to sign in again. GitHub asks who you are first.</p>
     <form method="post"><button>Sign out everywhere</button></form>`,
  );
}

export function guestsPage(
  repository: string,
  address: string,
  login: string,
  guests: { id: number; login: string; added_by_login: string; until: number; accepted: number }[],
  notice = "",
): Response {
  const rows = guests.map(
    (guest) =>
      `<li><strong>${escape(guest.login)}</strong> <small>invited by ${escape(guest.added_by_login)}, until ${new Date(guest.until).toISOString().slice(0, 10)}${guest.accepted ? "" : ", not joined yet"}</small>
       <form class="inline" method="post"><input type="hidden" name="remove" value="${guest.id}"><button class="other">Remove</button></form></li>`,
  );
  return page(
    `Guests of ${repository}`,
    `<p>Everyone who can push to ${escape(repository)} is in already. Guests see and post everything here for 30 days. They join at <code>${escape(address)}</code>, so send them that.</p>
     ${notice ? `<p><strong>${escape(notice)}</strong></p>` : ""}
     ${rows.length ? `<ul>${rows.join("")}</ul>` : "<p>Nobody's invited.</p>"}
     <form method="post"><input name="add" placeholder="GitHub name" required maxlength="39" autocomplete="off"> <button>Invite</button></form>
     <p><a href="/${escape(repository)}">Back to the board</a></p>`,
    200,
    new Headers(),
    login,
  );
}
