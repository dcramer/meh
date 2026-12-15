import { AppFrames } from "./app-frame.ts";
import { drawWhole } from "./cards.ts";
import type { AppReply, BlockRef, Call, Capabilities, Motion, Names, Page, Posted, Setup, Theme } from "./bridge.ts";
import { el, icon } from "./dom.ts";
import { type Entry, build } from "./entries.ts";
import { Log } from "./log.ts";
import { onSystemMotion } from "./motion.ts";
import type { Event, Id, Summary } from "./proto.ts";
import { Scroll } from "./scroll.ts";
import { duration } from "./time.ts";
import { Conversation, LiveText } from "./view.ts";
import { stateLine } from "./words.ts";

declare global {
  interface Window {
    ipc?: { postMessage(message: string): void };
    meh: Page;
  }
}

/** How long before asking again for events that never came. */
const ASK_AGAIN_MS = 3000;

let token: string | null = null;
let thread: Id | null = null;
let theme: Theme = "dark";
let capabilities: Capabilities = { device: "desktop", frames: null };
let names: Names = { devices: {}, profiles: {}, models: {} };
let summary: Summary | null = null;
/** Showing one block, and no conversation. */
let whole = false;
let log = new Log();
const live = new LiveText();

const post = (message: Posted) => window.ipc?.postMessage(JSON.stringify(message));
const send = (call: Call) => {
  if (token && thread) post({ token, thread, ...call });
};

/** Nobody sees this page's console, so mistakes in it go in the app's log. */
const broke = (error: unknown) => {
  // WebKit's stack is only the places, without what went wrong.
  const { name, message, stack = "" } = error instanceof Error ? error : { name: "Error", message: String(error) };
  send({ call: "broke", kind: name, error: message, stack });
};
addEventListener("error", (event) => {
  // Not a mistake: sizes that changed too late for one frame are told in the next.
  if (!event.error && event.message.startsWith("ResizeObserver loop")) return;
  broke(event.error ?? event.message);
});
addEventListener("unhandledrejection", (event) => broke(event.reason));

let calls = 0;
const waiting = new Map<number, (reply: AppReply) => void>();

const frames = new AppFrames({
  get theme() {
    return theme;
  },
  get capabilities() {
    return capabilities;
  },
  get whole() {
    return whole;
  },
  frameUrl: ({ seq, index }: BlockRef) =>
    capabilities.frames && thread ? `${capabilities.frames}${thread}/${seq}/${index}` : null,
  callApp: (block, method, params) =>
    new Promise((resolve) => {
      const id = ++calls;
      waiting.set(id, resolve);
      send({ call: "app", id, block, method, params });
    }),
  openLink: (url) => send({ call: "openLink", url }),
  openPanel: ({ seq, index }) => send({ call: "openPanel", name: "attachment", detail: `${seq}/${index}` }),
});

const title = el("h1");
const state = el("p");
const conversation = new Conversation();
conversation.el.setAttribute("role", "log");
const working = el("div", { class: "entry line", hidden: true }, el("span", { class: "mark" }, icon("running")), el("div"));
const catchingUp = el("div", { class: "entry line", hidden: true }, el("span"), el("div", {}, "Catching up."));
const column = el("main", {}, el("header", {}, title, state), conversation.el, working, catchingUp);
const latest = el("button", { class: "latest", hidden: true, onclick: () => scroll.toBottom() }, icon("down"), "Latest");
const box = el("div", { class: "scroll" }, column);
box.tabIndex = -1;
document.body.append(box, latest);

let seenAt = 0;
const scroll = new Scroll(box, conversation.el, () => showLatest());

function showLatest() {
  if (scroll.following) seenAt = log.events.length;
  latest.hidden = scroll.following || log.events.length <= seenAt;
}

/** From the log alone, so text arriving doesn't work it all out again. */
let built: Entry[] | null = null;

let drawing = 0;
/** Something else on the page already shows that it's working. */
let busy = false;
/** Once per frame at most, however fast text arrives. */
function draw() {
  drawing ||= requestAnimationFrame(drawNow);
}

function drawNow() {
  cancelAnimationFrame(drawing);
  drawing = 0;
  if (!summary) return;
  built ??= build(log.events);
  const entries = [...built, ...live.entries()];
  busy = entries.some((entry) => entry.is === "steps" && entry.active && entry.steps.some((step) => step.status === "running")) || live.arriving;
  conversation.update(entries, { send, frames, names, summary, now: Date.now() });
  drawState();
  askForMissing();
  scroll.settle();
  showLatest();
}

function drawState() {
  if (!summary) return;
  const now = Date.now();
  title.textContent = document.title = summary.title;
  state.textContent = stateLine(summary, log.events, now);
  const started = log.events.findLast((event) => event.kind === "turn_started");
  working.hidden = !summary.running || summary.question !== null || !started || busy;
  const words = started && [`Working for ${duration(now - started.at_ms)}.`, trouble].filter(Boolean).join(" ");
  if (words) working.lastElementChild!.textContent = words;
}

/** Why the agent isn't getting anywhere, until something else arrives. */
let trouble = "";

let asked: { after: number; at: number } | null = null;
function askForMissing() {
  const after = log.missingAfter;
  catchingUp.hidden = after === null;
  if (after === null) return void (asked = null);
  if (asked?.after === after && Date.now() - asked.at < ASK_AGAIN_MS) return;
  asked = { after, at: Date.now() };
  send({ call: "needEvents", after });
}

function add(events: Event[], next: Summary) {
  if (!summary || next.seq >= summary.seq) summary = next;
  if (log.add(events, next)) built = null;
  const last = log.events;
  live.settle(last.flatMap((event) => (event.kind === "agent_message" ? [event.id] : [])));
  if (last.at(-1)?.kind === "turn_finished") live.clear();
  trouble = "";
}

function setTheme(next: Theme) {
  theme = next;
  document.documentElement.dataset.theme = next;
}

const setMotion = (next: Motion) => void (document.documentElement.dataset.motion = next);

/** Calls need a thread, so the first one says it. */
let toldMotion = false;
function tellMotion() {
  if (toldMotion) return;
  toldMotion = true;
  onSystemMotion((lessMotion) => send({ call: "system", lessMotion }));
}

const page: Page = {
  start(setup: Setup) {
    token = setup.token;
    capabilities = setup.capabilities;
    names = setup.names;
    setTheme(setup.theme);
    setMotion(setup.motion);
    document.documentElement.style.setProperty("--pace", String(setup.pace ?? 1));
  },
  load(id, next, events, place) {
    for (const resolve of waiting.values()) resolve({ error: "The thread was closed." });
    waiting.clear();
    frames.clear();
    conversation.clear();
    live.clear();
    thread = id;
    log = new Log();
    built = null;
    summary = null;
    asked = null;
    add(events, next);
    seenAt = log.events.length;
    drawNow();
    if (!place || !scroll.goTo(place)) scroll.toBottom();
    tellMotion();
  },
  only(id, ref, block) {
    thread = id;
    whole = true;
    frames.clear();
    document.body.replaceChildren(drawWhole(block, ref, { send, frames }));
  },
  append(event, next) {
    if (!thread) return;
    add([event], next);
    draw();
  },
  live(next) {
    if (!thread) return;
    trouble = next.live === "trouble" ? next.text : "";
    if (next.live === "trouble") return drawState();
    if (log.events.some((event) => event.kind === "agent_message" && event.id === next.message)) return;
    live.add(next, Date.now());
    draw();
  },
  theme(next) {
    setTheme(next);
    frames.changed();
  },
  motion: setMotion,
  capabilities(next) {
    capabilities = next;
    frames.changed();
  },
  names(next) {
    names = next;
    conversation.redraw();
    draw();
  },
  reply(text) {
    conversation.question?.answer(text);
  },
  latest() {
    scroll.toBottom();
  },
  appReply(id, reply) {
    waiting.get(id)?.(reply);
    waiting.delete(id);
  },
};

Object.defineProperty(window, "meh", { value: Object.freeze(page) });

setInterval(() => {
  drawState();
  askForMissing();
}, 5000);

/** What the page and its web view do with a key themselves: moving, copying, pressing buttons. */
const OWN_KEYS = /^(?:Tab|Arrow.*|Page.*|Home|End)$/;
const HELD_KEYS = /^(?:Shift|Control|Alt|Meta|CapsLock)$/;
/** You're typing to the app, which takes the keyboard back once you pause. Until then every key is for it. */
let typing = false;

document.addEventListener("keydown", (event) => {
  if (event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement) return;
  const { key, ctrlKey: ctrl, metaKey: meta, altKey: alt, shiftKey: shift } = event;
  if (HELD_KEYS.test(key) || event.isComposing) return;
  if (!typing) {
    const plain = !ctrl && !meta && !alt;
    const choice = plain && !event.repeat && /^[1-9]$/.test(key) ? conversation.question?.choices[Number(key) - 1] : undefined;
    if (choice !== undefined) {
      event.preventDefault();
      conversation.question!.answer(choice);
      return;
    }
    if (OWN_KEYS.test(key)) return;
    if (plain && (key === " " || key === "Enter")) return;
    if ((ctrl || meta) && !shift && !alt && /^[ac]$/i.test(key)) return;
  }
  typing = true;
  event.preventDefault();
  send({ call: "key", key, ctrl, meta, alt, shift });
});

document.addEventListener(
  "pointerdown",
  () => {
    typing = false;
    send({ call: "pressed" });
  },
  { capture: true, passive: true },
);
document.documentElement.addEventListener("mouseenter", () => send({ call: "entered" }));
// A click in an app's frame doesn't reach this page, but it takes the focus.
window.addEventListener("blur", () => {
  if (document.activeElement instanceof HTMLIFrameElement) send({ call: "pressed" });
});

let told: string | null = null;
let telling: ReturnType<typeof setTimeout> | undefined;
box.addEventListener(
  "scroll",
  () => {
    clearTimeout(telling);
    const from = thread;
    telling = setTimeout(() => {
      const place = scroll.place;
      const now = `${thread} ${JSON.stringify(place)}`;
      if (thread !== from || now === told) return;
      told = now;
      send({ call: "place", place });
    }, 250);
  },
  { passive: true },
);

post({ call: "ready" });
