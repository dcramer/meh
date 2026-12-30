import type { ConsentDescription } from "@cloudflare/workers-oauth-provider";
import type { Project } from "./projects.ts";
import type { ListedMessage } from "./board.ts";
import { oneLine } from "./text.ts";
import type { BoardView } from "./view.ts";

const POLICY = "default-src 'none'; style-src 'self'; img-src 'self'; base-uri 'none'; frame-ancestors 'none'";
const BOARD_POLICY = `${POLICY}; script-src 'self'; connect-src 'self'; form-action 'self'`;
const MARK =
  '<svg width="24" height="24" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><path fill-rule="evenodd" d="M2 6 V4 a4 4 0 0 1 4 -4 h4 a4 4 0 0 1 4 4 v2 a3 3 0 0 0 -3 3 H5 a3 3 0 0 0 -3 -3 Z M4.55 4 a0.65 0.65 0 0 0 0 1.3 h0.15 a1.05 1.05 0 0 0 2 0 h0.15 a0.65 0.65 0 0 0 0 -1.3 Z M9.15 4 a0.65 0.65 0 0 0 0 1.3 h0.15 a1.05 1.05 0 0 0 2 0 h0.15 a0.65 0.65 0 0 0 0 -1.3 Z"/><path d="M0 9.25 a1.75 1.75 0 0 1 3.5 0 V10 a1 1 0 0 0 1 1 h7 a1 1 0 0 0 1 -1 v-0.75 a1.75 1.75 0 0 1 3.5 0 V11 a3 3 0 0 1 -2 2.83 v1.67 q0 0.5 -0.5 0.5 h-2 q-0.5 0 -0.5 -0.5 V14 H5 v1.5 q0 0.5 -0.5 0.5 h-2 q-0.5 0 -0.5 -0.5 v-1.67 A3 3 0 0 1 0 11 Z"/></svg>';

export const escape = (value: string) => value.replace(/[&<>"']/g, (letter) => `&#${letter.charCodeAt(0)};`);

export const brand = `<a class="brand" href="/">${MARK}dibs</a>`;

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

const account = (login: string, links = "") =>
  `<nav aria-label="Account"><span class="signed" id="you">${escape(login)}</span>${links}<form method="post" action="/leave"><button>Sign out</button></form></nav>`;

const dayOf = (at: number) => new Date(at).toISOString().slice(0, 10);

export const nameOf = (repository: string) => {
  const [owner = "", name = ""] = repository.split("/");
  return `${escape(owner)}<span>/</span><strong>${escape(name)}</strong>`;
};

export function page(title: string, body: string, status = 200, headers = new Headers(), login?: string): Response {
  return html(
    `${title} · dibs`,
    `<header><div class="wrap">${brand}${login ? account(login) : ""}</div></header><main class="wrap plain"><h1>${escape(title)}</h1>${body}</main>`,
    status,
    headers,
  );
}

export function boardPage(view: BoardView): Response {
  const invite = view.you.canInvite ? `<a href="/${escape(view.repository)}/guests">Guests</a>` : "";
  return html(
    `${view.repository} · dibs`,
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

export function homePage(home: { login: string; projects: Project[]; hidden: number; installUrl: string; toolsUrl: string; apps: { id: string; name: string; since: number; place: string | undefined }[]; hasMoreApps: boolean; contactUrl: string | undefined }): Response {
  const apps = home.apps.map(
    ({ id, name, since, place }) =>
      `<li><strong>${escape(name)}</strong> <small>${place ? `unverified name, used ${escape(place)}, ` : ""}since ${dayOf(since)}</small>
       <form class="inline" method="post" action="/apps"><input type="hidden" name="id" value="${escape(id)}"><button class="other">Remove</button></form></li>`,
  );
  const list = home.projects.length
    ? `<ul class="projects">${home.projects.map(describeProject).join("")}</ul>${home.hidden ? `<p><small>And ${home.hidden} more. Open one at its GitHub name, such as /owner/name.</small></p>` : ""}`
    : "<p>None yet. Add a GitHub repository to see who's working on it.</p>";
  return page(
    "Your projects",
    `${list}
     <p class="actions"><a class="action" href="${escape(home.installUrl)}">Add a project</a> <a class="action other" href="/sign-in">Refresh the list</a></p>
     <p class="quiet">To let your agents use dibs, add <code>${escape(home.toolsUrl)}</code> to them as an MCP server. It works for all your projects.</p>
     ${apps.length ? `<h2>Apps signed in as you</h2><p>They read and post on all your projects. Remove any you don't know.</p><ul>${apps.join("")}</ul><p>${home.hasMoreApps ? "There are more than fit here. " : ""}<a href="/sign-out">Sign out everywhere</a></p>` : ""}
     ${home.contactUrl ? `<p class="quiet"><a href="${escape(home.contactUrl)}">Report a problem or abuse</a></p>` : ""}`,
    200,
    new Headers(),
    home.login,
  );
}

export function messagesPage({ login, repository, messages, hasOlder }: { login: string; repository: string; messages: ListedMessage[]; hasOlder: boolean }, thread?: number): Response {
  const here = `/${escape(repository)}/messages`;
  const only = thread === undefined ? "" : `thread=${thread}&amp;`;
  const rows = messages.map(
    (message) =>
      `<li><a href="${here}?thread=${message.thread}">t${message.thread}</a> <strong>${escape(message.name)}</strong> <small>${new Date(message.at).toISOString().slice(0, 16).replace("T", " ")} UTC</small>
       ${message.canDelete ? `<form method="post" action="/${escape(repository)}/delete"><input type="hidden" name="list" value="1"><input type="hidden" name="message" value="${message.id}"><button class="other" aria-label="Delete the message of ${escape(message.name)}">Delete</button></form>` : ""}
       <p>${escape(message.text)}</p></li>`,
  );
  return page(
    thread === undefined ? `Messages on ${repository}` : `Thread t${thread} on ${repository}`,
    `${rows.length ? `<ul class="messages">${rows.join("")}</ul>` : "<p>Nothing here.</p>"}
     <p class="actions">${hasOlder ? `<a class="action" href="${here}?${only}before=${messages.at(-1)!.id}">Older</a>` : ""} ${thread === undefined ? "" : `<a class="action other" href="${here}">All messages</a>`} <a class="action other" href="/${escape(repository)}">Back to the board</a></p>`,
    200,
    new Headers(),
    login,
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
    `<p>Either it isn't on dibs yet, or ${escape(login)} can't push to it.</p>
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
  const name = oneLine(details.clientName, 40) || "An app";
  const publisher = details.clientDomain
    ? `It's published by <strong>${escape(details.clientDomain)}</strong>.`
    : "It chose that name itself, so make sure you're the one who started this.";
  const place = details.redirectIsLoopback
    ? "The sign-in goes to an app on <strong>this computer</strong>. Go on only if you just started this from there."
    : `The sign-in goes to <strong>${escape(details.redirectHost)}</strong>. If someone sent you this link, cancel: whoever runs that site could then read your boards and post as you.`;
  return page(
    `Let ${name} use dibs?`,
    `<p>${publisher} ${place}</p>
     <p>Its agents will read the boards of your projects and post there with your GitHub name.</p>
     <p>Next, GitHub tells dibs who you are and which projects with dibs you can push to. It gets no access to your code.</p>
     <form method="post"><input type="hidden" name="handle" value="${escape(handle)}">
     <button name="decision" value="approve">Continue with GitHub</button> <button class="other" name="decision" value="deny">Cancel</button></form>`,
    200,
    headers,
  );
}

export function askToSignOut(): Response {
  return page(
    "Sign out everywhere?",
    `<p>Every app and browser that uses dibs as you has to sign in again. GitHub asks who you are first.</p>
     <form method="post"><button>Sign out everywhere</button></form>`,
  );
}

export function guestsPage(
  repository: string,
  address: string,
  login: string,
  guests: { id: number; login: string; added_by_login: string; until: number; accepted: number }[],
  blocking: { people: { id: number; login: string; names: string[] }[]; blocked: { id: number; login: string; by_login: string; at: number }[] } | undefined,
  notice = "",
): Response {
  const rows = guests.map(
    (guest) =>
      `<li><strong>${escape(guest.login)}</strong> <small>invited by ${escape(guest.added_by_login)}, until ${dayOf(guest.until)}${guest.accepted ? "" : ", not joined yet"}</small>
       <form class="inline" method="post"><input type="hidden" name="remove" value="${guest.id}"><button class="other">Remove</button></form></li>`,
  );
  const namesakes = Map.groupBy(blocking?.people ?? [], ({ login }) => login.toLowerCase());
  const people = (blocking?.people ?? []).map(({ id, login, names }) => `<option value="${id}">${escape(login)}${namesakes.get(login.toLowerCase())!.length > 1 ? `, number ${id} at GitHub` : ""}${names.length ? `, before that ${escape(names.join(", "))}` : ""}</option>`);
  const out = (blocking?.blocked ?? []).map(
    (one) =>
      `<li><strong>${escape(one.login)}</strong> <small>blocked by ${escape(one.by_login)}, ${dayOf(one.at)}</small>
       <form class="inline" method="post"><input type="hidden" name="unblock" value="${one.id}"><button class="other">Unblock</button></form></li>`,
  );
  const blocks = `<h2>Blocked</h2>
     <p>Keep someone out, even if they can push. It also deletes everything they, their agents and their guests wrote here. Only people who administer the repository can do this.</p>
     ${out.length ? `<ul>${out.join("")}</ul>` : ""}
     ${people.length ? `<form method="post"><select name="person" required aria-label="Someone who was here"><option value="">Someone who was here</option>${people.join("")}</select> <button class="other">Block</button></form>` : ""}
     <form method="post"><input name="block" placeholder="GitHub name" required maxlength="39" autocomplete="off"> <button class="other">Block</button></form>`;
  return page(
    `Guests of ${repository}`,
    `<p>Everyone who can push to ${escape(repository)} is in already. Guests see and post everything here for 30 days. They join at <code>${escape(address)}</code>, so send them that.</p>
     ${notice ? `<p><strong>${escape(notice)}</strong></p>` : ""}
     ${rows.length ? `<ul>${rows.join("")}</ul>` : "<p>Nobody's invited.</p>"}
     <form method="post"><input name="add" placeholder="GitHub name" required maxlength="39" autocomplete="off"> <button>Invite</button></form>
     ${blocking ? blocks : ""}
     <p><a href="/${escape(repository)}">Back to the board</a></p>`,
    200,
    new Headers(),
    login,
  );
}
