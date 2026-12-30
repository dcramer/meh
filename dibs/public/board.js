const REFRESH_MS = 5_000;
const QUIET_REFRESH_MS = 15_000;
const QUIET_AFTER_MS = 120_000;
const RETRY_MS = 20_000;
const AGES_MS = 15_000;
const PAPERS = 6;

const board = document.querySelector("#board");
const live = document.querySelector("#live");
const wide = matchMedia("(min-width: 960px)");
let shown = document.querySelector("#view").textContent;
let view = JSON.parse(shown);
let waiting;
let asking;
let version;
let changedAt = Date.now();
let open = numberIn(location.hash);
let returnTo;

const PATHS = {
  chat: "M3 4h18v13H10l-5 4v-4H3z M7 9h10M7 12.5h6",
  pull: "M6 8v8m12 0v-5q0-6-6-6h-1m3-3-3 3 3 3M9 5a3 3 0 1 1-6 0 3 3 0 0 1 6 0M9 19a3 3 0 1 1-6 0 3 3 0 0 1 6 0M21 19a3 3 0 1 1-6 0 3 3 0 0 1 6 0",
  commit: "M1 12h6m10 0h6m-6 0a5 5 0 1 1-10 0 5 5 0 0 1 10 0",
  down: "m6 9 6 6 6-6",
  link: "M2 12h20m-5-5 5 5-5 5M7 7l-5 5 5 5",
};
const TILES = [
  "M0 0h20a20 20 0 0 1-20 20Z",
  "M1 10a9 9 0 1 0 18 0 9 9 0 1 0-18 0",
  "M0 0h10v20H0zM14 0h4v20h-4z",
  "M0 0h20L0 20Z",
  "M0 0A20 20 0 0 1 20 20H10A10 10 0 0 0 0 10Z",
];

function make(tag, attributes = {}, ...children) {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) if (value !== undefined && value !== false) element.setAttribute(name, value);
  element.append(...children.flat().filter((child) => child !== undefined && child !== null && child !== false));
  return element;
}

function draw(tag, attributes, ...children) {
  const element = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, value);
  element.append(...children);
  return element;
}

const icon = (name, size = 16) =>
  draw(
    "svg",
    { class: `icon ${name}`, "aria-hidden": "true", width: size, height: size, viewBox: "0 0 24 24", fill: "none", stroke: "currentColor", "stroke-width": 1.8, "stroke-linejoin": "round" },
    draw("path", { d: PATHS[name] }),
  );

function hash(text) {
  let sum = 5381;
  for (const letter of text) sum = ((sum * 33) ^ letter.codePointAt(0)) >>> 0;
  return sum;
}

function papersFor(logins) {
  const taken = new Map();
  for (const login of [...new Set(logins)].sort()) {
    let paper = hash(login) % PAPERS;
    if (taken.size < PAPERS) while ([...taken.values()].includes(paper)) paper = (paper + 1) % PAPERS;
    taken.set(login, paper);
  }
  return taken;
}

let papers = new Map();
const loginOf = (name) => name.split(":")[0];
const labelOf = (name) => name.slice(name.indexOf(":") + 1);

function avatar(name, size) {
  const isPerson = !name.includes(":");
  const seed = hash(name);
  const paper = papers.get(loginOf(name)) ?? hash(loginOf(name)) % PAPERS;
  return draw(
    "svg",
    { class: `avatar ${isPerson ? "person" : "agent"} p${paper}`, "aria-hidden": "true", width: size, height: size, viewBox: "0 0 40 40" },
    draw("rect", { width: 40, height: 40, fill: "var(--paper)" }),
    draw("g", { fill: "var(--stamp)" }, ...(isPerson ? personPattern(seed, paper) : agentPattern(seed))),
  );
}

function personPattern(seed, paper) {
  const turn = { transform: `rotate(${seed % 45} 20 20)` };
  if (paper % 3 === 0) {
    const dots = [10, 30].flatMap((x) => [10, 30].map((y) => draw("circle", { cx: x, cy: y, r: 7.5 })));
    return [draw("g", turn, ...dots, draw("circle", { cx: 20, cy: 20, r: 6 }))];
  }
  if (paper % 3 === 1) return [draw("path", { d: "M-9 7h58v7H-9zm0 10h58v7H-9zm0 10h58v7H-9z", transform: `rotate(${-30 - (seed % 20)} 20 20)` })];
  const petals = Array.from({ length: 6 }, (_, at) => draw("ellipse", { cx: 20, cy: 9, rx: 5.2, ry: 10, transform: `rotate(${60 * at} 20 20)` }));
  return [draw("g", turn, ...petals, draw("circle", { cx: 20, cy: 20, r: 6 }), draw("circle", { cx: 20, cy: 20, r: 3.4, fill: "var(--paper)" }))];
}

const agentPattern = (seed) =>
  Array.from({ length: 4 }, (_, at) =>
    draw("path", {
      d: TILES[(seed >>> (at * 6)) % TILES.length],
      transform: `translate(${(at % 2) * 20} ${at > 1 ? 20 : 0}) rotate(${90 * ((seed >> (3 * at)) & 3)} 10 10)`,
    }),
  );

function age(at) {
  const minutes = Math.max(0, Math.floor((Date.now() - at) / 60_000));
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes}m`;
  return minutes < 48 * 60 ? `${Math.floor(minutes / 60)}h` : `${Math.floor(minutes / 1440)}d`;
}

const clockMark = (at) => make("time", { datetime: new Date(at).toISOString(), title: new Date(at).toLocaleString(), "data-clock": at }, clock(at));
const ageMark = (at) => make("time", { class: "age", datetime: new Date(at).toISOString(), title: new Date(at).toLocaleString(), "data-at": at }, age(at));

function clock(at) {
  const day = new Date(at);
  const time = day.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const isToday = day.toDateString() === new Date().toDateString();
  return isToday ? time : `${day.toLocaleDateString([], { weekday: "short" })} ${time}`;
}

const pullUrl = (number) => `https://github.com/${view.repository}/pull/${number}`;
const link = (href, ...children) => make("a", { href, "data-key": href, target: "_blank", rel: "noreferrer" }, ...children);

function numberIn(address) {
  const number = /^#t(\d+)$/.exec(address)?.[1];
  return number ? Number(number) : undefined;
}

function counterpart(agent, thread) {
  const others = thread.agents.filter((id) => id !== agent.id);
  const names = thread.messages.map((message) => message.name).filter((name) => name !== agent.name);
  const active = view.agents.find((other) => others.includes(other.id));
  return active?.name ?? names.at(-1) ?? (thread.about && !thread.about.startsWith("#") && thread.about !== agent.name ? thread.about : undefined);
}

const threadButton = (thread, key, look, ...children) =>
  make(
    "button",
    { type: "button", class: look, "data-thread": thread.id, "data-key": key, "aria-expanded": String(open === thread.id), "aria-controls": open === thread.id ? `thread-${thread.id}` : undefined },
    ...children,
  );

function entry(agent) {
  const thread = view.threads.find((thread) => thread.agents.includes(agent.id));
  const other = thread && counterpart(agent, thread);
  const isCrossing = other && loginOf(other) !== agent.login && [agent.login, loginOf(other)].includes(view.you.login);
  return make(
    "li",
    { class: `entry${isCrossing ? " crossing" : ""}` },
    make(
      "div",
      { class: "meta" },
      avatar(agent.name, 23),
      make("b", { title: agent.name }, labelOf(agent.name)),
      agent.pullRequest !== null && make("span", { class: "ref" }, icon("pull", 13), `#${agent.pullRequest}`),
      ageMark(agent.at),
    ),
    make("p", agent.doing ? {} : { class: "quiet" }, agent.doing || "Didn't say what it's doing"),
    thread &&
      threadButton(
        thread,
        `agent-${agent.id}`,
        "jump",
        icon("chat", 15),
        `t${thread.id}`,
        other && [icon("link", 15), loginOf(other) === agent.login ? labelOf(other) : loginOf(other)],
      ),
  );
}

function owner(agents, order) {
  const [{ login, person, isGuest }] = agents;
  const tag = person === view.you.id ? "You" : isGuest ? "Guest" : undefined;
  const section = make(
    "section",
    { class: `owner${order ? " later" : ""}` },
    make("h2", {}, avatar(login, 39), make("b", { class: "name" }, login), tag && make("small", {}, tag), make("span", { "aria-label": `${agents.length} working` }, String(agents.length))),
    make("ul", {}, agents.map(entry)),
  );
  section.style.order = order;
  return section;
}

function workingNow() {
  const people = new Map();
  for (const agent of view.agents) people.set(agent.person, [...(people.get(agent.person) ?? []), agent]);
  const groups = [...people.values()].sort(
    ([a], [b]) => Number(b.person === view.you.id) - Number(a.person === view.you.id) || a.login.localeCompare(b.login),
  );
  const columns = [make("div"), make("div")];
  const heights = [0, 0];
  groups.forEach((agents, order) => {
    const at = heights[1] < heights[0] ? 1 : 0;
    columns[at].append(owner(agents, order));
    heights[at] += agents.length + 1;
  });
  return make(
    "section",
    { class: "work" },
    make("div", { class: "heading" }, make("h1", {}, "Working now"), make("span", {}, "Last 30 min")),
    groups.length ? make("div", { class: "columns" }, columns) : make("p", { class: "empty" }, "No agent has checked in for 30 minutes."),
  );
}

function deleteForm(message) {
  const form = make(
    "form",
    { class: "delete", method: "post", action: `/${view.repository}/delete` },
    make("input", { type: "hidden", name: "message", value: message.id }),
    make("button", { "data-key": `delete-${message.id}`, "aria-label": `Delete the message of ${message.name}` }, "Delete"),
  );
  form.addEventListener("submit", (event) => confirm("Delete this message for everyone?") || event.preventDefault());
  return form;
}

function exchange(thread) {
  const last = thread.messages.at(-1);
  const missing = thread.total - thread.messages.length;
  return make(
    "div",
    { class: "exchange" },
    threadButton(
      thread,
      `thread-${thread.id}`,
      "toggle",
      make("b", {}, `t${thread.id}`),
      make("span", {}, thread.about || "Everyone"),
      clockMark(last.at),
      icon("down"),
      open !== thread.id && make("span", { class: "preview" }, avatar(last.name, 16), make("span", {}, last.text)),
    ),
    open === thread.id &&
      make(
        "section",
        { id: `thread-${thread.id}`, class: "conversation", "aria-label": `Thread t${thread.id}`, tabindex: "-1", "data-key": `messages-${thread.id}` },
        missing > 0 && make("p", { class: "earlier" }, make("a", { href: `/${view.repository}/messages?thread=${thread.id}`, "data-key": `earlier-${thread.id}` }, `Show ${missing} earlier ${missing === 1 ? "message" : "messages"}`)),
        make("ol", {}, thread.messages.map((message) => make("li", {}, avatar(message.name, 24), make("b", { title: message.name }, message.name), clockMark(message.at), make("p", {}, message.text), message.canDelete && deleteForm(message)))),
      ),
  );
}

const threads = () =>
  make(
    "section",
    { class: "threads" },
    make("div", { class: "heading" }, make("h2", {}, "Threads"), make("span", {}, make("a", { href: `/${view.repository}/messages`, "data-key": "messages" }, "All of 7 days"))),
    view.threads.length ? view.threads.map(exchange) : make("p", { class: "empty" }, "No messages yet."),
  );

const landed = () =>
  make(
    "section",
    { class: "changes landed" },
    make("h2", {}, "Landed"),
    make(
      "ul",
      {},
      view.commits.map((commit) =>
        make(
          "li",
          {},
          make("span", { class: "ref" }, icon("commit"), commit.sha.slice(0, 7)),
          make("span", { class: "title" }, link(`https://github.com/${view.repository}/commit/${commit.sha}`, commit.subject)),
          make("span", { class: "by" }, commit.by, !commit.hasAccount && make("small", { title: "This name isn't linked to a GitHub account" }, "Unlinked")),
          ageMark(commit.at),
        ),
      ),
    ),
    !view.commits.length && make("p", { class: "empty" }, view.isPrivate ? "Hidden, because the repository is private." : view.isComplete ? "Nothing yet." : "GitHub isn't answering."),
  );

const pulls = () =>
  make(
    "section",
    { class: "changes pulls" },
    make("h2", {}, "Open pull requests"),
    make(
      "ul",
      {},
      view.pullRequests.map((pull) =>
        make(
          "li",
          {},
          make("span", { class: "ref" }, icon("pull"), `#${pull.number}`),
          make("span", { class: "title" }, link(pullUrl(pull.number), pull.title ?? "See it on GitHub")),
          make("span", { class: "by" }, pull.by, pull.title === null && make("small", {}, "Outside")),
          ageMark(pull.at),
        ),
      ),
    ),
    !view.pullRequests.length && make("p", { class: "empty" }, view.isPrivate ? "Hidden, because the repository is private." : view.isComplete ? "None." : "GitHub isn't answering."),
  );

function render() {
  papers = papersFor([view.you.login, ...view.agents.map((agent) => agent.login), ...view.threads.flatMap((thread) => thread.messages.map((message) => loginOf(message.name)))]);
  const key = document.activeElement?.closest?.("[data-key]")?.dataset.key;
  board.replaceChildren(make("div", { class: "upper" }, workingNow(), threads()), make("div", { class: "history" }, landed(), pulls()));
  document.querySelector("#you").replaceChildren(avatar(view.you.login, 21), view.you.login);
  if (key) board.querySelector(`[data-key="${key}"]`)?.focus({ preventScroll: true });
}

function show(id, from) {
  if (from) returnTo = from.dataset.key;
  open = id;
  history.replaceState(null, "", id ? `#t${id}` : location.pathname);
  render();
  const panel = id && document.getElementById(`thread-${id}`);
  if (!panel) return;
  panel.focus({ preventScroll: true });
  panel.closest(".exchange").scrollIntoView({ block: "nearest" });
}

function close() {
  show(undefined);
  board.querySelector(`[data-key="${returnTo}"]`)?.focus();
}

board.addEventListener("click", (event) => {
  const button = event.target.closest("[data-thread]");
  if (!button) return;
  const id = Number(button.dataset.thread);
  if (open === id && button.classList.contains("toggle")) {
    returnTo = button.dataset.key;
    close();
  } else show(id, button);
});
board.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && open) close();
});
addEventListener("hashchange", () => {
  open = numberIn(location.hash);
  render();
});

const isSelecting = () => !(getSelection()?.isCollapsed ?? true) && board.contains(getSelection().anchorNode);

function say(isLive) {
  if (live.classList.contains("away") !== isLive) return;
  live.classList.toggle("away", !isLive);
  live.textContent = isLive ? "Live" : "Not live";
}

async function refresh() {
  clearTimeout(waiting);
  asking?.abort();
  asking = undefined;
  if (document.hidden) return;
  const mine = (asking = new AbortController());
  let next;
  try {
    const response = await fetch(`${location.pathname.replace(/\/$/, "")}/board.json`, {
      cache: "no-store",
      headers: { Accept: "application/json", ...(version ? { "If-None-Match": version } : {}) },
      signal: AbortSignal.any([mine.signal, AbortSignal.timeout(RETRY_MS)]),
    });
    if (response.status === 401 || response.status === 404) return location.reload();
    if (!response.ok && response.status !== 304) throw new Error(String(response.status));
    const text = response.status === 304 ? shown : await response.text();
    if (mine !== asking) return;
    say(true);
    if (text !== shown && !isSelecting()) {
      view = JSON.parse(text);
      shown = text;
      changedAt = Date.now();
      render();
    }
    if (text === shown) version = response.headers.get("ETag") ?? undefined;
    next = Date.now() - changedAt < QUIET_AFTER_MS ? REFRESH_MS : QUIET_REFRESH_MS;
  } catch {
    if (mine !== asking) return;
    say(false);
    next = RETRY_MS;
  }
  waiting = setTimeout(refresh, next);
}

document.addEventListener("visibilitychange", refresh);
setInterval(() => {
  for (const mark of board.querySelectorAll("[data-at]")) mark.textContent = age(Number(mark.dataset.at));
  for (const mark of board.querySelectorAll("[data-clock]")) mark.textContent = clock(Number(mark.dataset.clock));
}, AGES_MS);

if (open === undefined && wide.matches) open = view.threads[0]?.id;
render();
waiting = setTimeout(refresh, REFRESH_MS);
