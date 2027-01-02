import type { Posted } from "../src/bridge.ts";
import type { Block, Event } from "../src/proto.ts";
import { addressOf, appOn } from "./apps.ts";
import { inBrief } from "./brief.ts";
import { type Scene, names, scenes, summaryAfter, usage } from "./scenes.ts";
import { looks } from "./looks.ts";
import { many, script } from "./script.ts";

const find = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const page = find<HTMLIFrameElement>("page").contentWindow as Window;
const token = crypto.randomUUID();
const threads: Record<string, Scene> = { ...scenes(Date.now()), script: many(3, Date.now()) };
const frames = `http://meh-app.localhost:${location.port}/`;
const app = appOn("desktop");
const themes = Object.values(looks);
let look = matchMedia("(prefers-color-scheme: light)").matches ? looks.meh_light : looks.meh_dark;
let scene: Scene = threads.finished!;
let timer: ReturnType<typeof setInterval> | undefined;
let slow = false;
let covered = 0;
let away: string | null = null;

function show(name: string) {
  clearInterval(timer);
  scene = structuredClone(threads[name]!);
  page.meh.hear({ tell: "made", thread: scene.thread, made: scene.made ?? [] });
  page.meh.hear({ tell: "screens", thread: scene.thread, open: scene.open ?? [] });
  page.meh.hear({ tell: "subthreads", thread: scene.thread, now: scene.subthreads ?? {} });
  page.meh.hear({ tell: "held", thread: scene.thread, held: scene.held ?? null });
  page.meh.hear({ tell: "permissions", thread: scene.thread, rows: scene.permissions ?? [] });
  page.meh.hear({ tell: "awaitedSignIns", thread: scene.thread, rows: scene.awaitedSignIns ?? [] });
  page.meh.hear({ tell: "automationFindings", thread: scene.thread, rows: scene.automationFindings ?? [] });
  page.meh.hear({ tell: "load", thread: scene.thread, summary: scene.summary, events: scene.events.map(inBrief), place: null, sending: [], picturesHere: [] });
  const { live, then, workflow } = scene;
  if (workflow) page.meh.hear({ tell: "workflow", ...workflow });
  if (name === "script") return play();
  if (then) {
    const next = () => {
      const kind = then.shift();
      if (!kind) return clearInterval(timer);
      push(kind);
    };
    timer = setInterval(next, slow ? 3000 : 1200);
  }
  if (!live) return;
  let at = 0;
  timer = setInterval(() => {
    const append = live.text.slice(at, (at += 3));
    if (append) return page.meh.hear({ tell: "live", live: { live: "text", message: live.message, append } });
    clearInterval(timer);
    push({ kind: "agent_message", id: live.message, content: [{ type: "text", text: live.text }] });
    push({ kind: "turn_finished", outcome: "finished", usage });
  }, 30);
}

function play() {
  const told = script();
  timer = setInterval(() => {
    const next = told.shift();
    if (!next) return clearInterval(timer);
    if ("live" in next) return page.meh.hear({ tell: "live", live: next.live });
    push(next.event);
  }, slow ? 400 : 60);
}

function push(kind: object, skip = false) {
  const event = { seq: scene.events.length + 1, at_ms: Date.now(), ...kind } as Event;
  scene.events.push(event);
  scene.summary = summaryAfter(scene.summary, event);
  if (!skip) page.meh.hear({ tell: "append", event: inBrief(event), summary: scene.summary });
}

function received(message: Posted) {
  find("calls").prepend(`${JSON.stringify(message)}\n`);
  if (message.call === "ready" || message.token !== token || message.thread !== scene.thread) return;
  switch (message.call) {
    case "frame":
      page.meh.hear({ tell: "frame", id: message.id, address: addressOf(frames, scene.thread, message) });
      break;
    case "needEvents":
      for (const event of scene.events.slice(message.after)) page.meh.hear({ tell: "append", event: inBrief(event), summary: scene.summary });
      break;
    case "needStep": {
      const { seq } = message;
      const step = scene.events[seq - 1];
      setTimeout(() => page.meh.hear({ tell: "step", seq, step: step?.kind === "step" ? step : null }), slow ? 1500 : 30);
      break;
    }
    case "answer":
      push({ kind: "answered", id: message.question, answer: message.text, device: Object.keys(names.devices)[1] });
      break;
    case "dismissQuestion":
      push({ kind: "question_withdrawn", id: message.question, question: "", dismissed: true });
      break;
    case "declinePermission":
      scene.permissions = scene.permissions?.filter(({ id }) => id !== message.permission);
      page.meh.hear({ tell: "permissions", thread: scene.thread, rows: scene.permissions ?? [] });
      return push({ kind: "note", text: "You didn't add Postgres", permission: { id: message.permission, end: "declined" } });
    case "dismissAutomationFinding":
      scene.automationFindings = scene.automationFindings?.filter(({ id }) => id !== message.run);
      page.meh.hear({ tell: "automationFindings", thread: scene.thread, rows: scene.automationFindings ?? [] });
      break;
    case "pauseAutomation":
      scene.automationFindings = scene.automationFindings?.map((row) =>
        row.automationId === message.automation ? { ...row, isPaused: true } : row,
      );
      page.meh.hear({ tell: "automationFindings", thread: scene.thread, rows: scene.automationFindings ?? [] });
      break;
    case "dontResume":
      push({ kind: "paused", window: "", until_ms: Date.now(), auto_resume: false, tries_again: false });
      break;
    case "resume":
      push({ kind: "user_message", id: `resume ${scene.events.length}`, content: [{ type: "text", text: "Carry on where you left off." }], device: Object.keys(names.devices)[1], queued: false });
      push({ kind: "turn_started" });
      break;
    case "signIn":
      push({ kind: "resumed" });
      break;
    case "editMessage": {
      const before = scene.events.findLast((event) => (event.kind === "user_message" || event.kind === "message_edited") && event.id === message.message) as { content: Block[] };
      const others = before.content.filter((block) => block.type !== "text");
      push({ kind: "message_edited", id: message.message, content: [...others, { type: "text", text: message.text }] });
      push({ kind: "message_held", id: message.message, held: false });
      break;
    }
    case "removeMessage":
      push({ kind: "message_removed", id: message.message });
      break;
    case "beginEdit":
      push({ kind: "message_held", id: message.message, held: true });
      break;
    case "leaveEdit":
    case "sendNow":
      push({ kind: "message_held", id: message.message, held: false });
      break;
    case "moveMessage":
      push({ kind: "message_moved", id: message.message, before: message.before });
      break;
    case "interrupt":
      push({ kind: "turn_finished", outcome: "interrupted", usage, goes_on: true });
      push({ kind: "turn_started" });
      push({ kind: "delivered", messages: waiting() });
      break;
    case "cancelWait":
      push({ kind: "wait_over", id: message.wait, end: "cancelled", note: "You stopped it waiting." });
      break;
    case "editGoal":
      push({ kind: "goal_edited", id: message.goal, text: message.text });
      break;
    case "resumeGoal":
      push({ kind: "goal_resumed", id: message.goal });
      push({ kind: "turn_started" });
      break;
    case "clearGoal":
      push({ kind: "goal_over", id: message.goal, end: "cleared" });
      break;
    case "bringMedia":
      bring(message);
      break;
    case "leaveMedia":
      clearInterval(bringing.get(message.file));
      break;
    case "app":
      page.meh.hear({ tell: "appReply", id: message.id, reply: { result: { content: [{ type: "text", text: "The dev host did nothing." }] } } });
  }
  settles(message);
}

const bringing = new Map<string, ReturnType<typeof setInterval>>();

function bring({ file, bytes }: Extract<Posted, { call: "bringMedia" }>) {
  clearInterval(bringing.get(file));
  if (!slow) return page.meh.hear({ tell: "media", file, comes: { is: "here" } });
  const all = Math.round(bytes / 1e6) || 13;
  let part = 0;
  const comes = setInterval(() => {
    part = Math.min(1, part + 0.02);
    const isHere = part === 1;
    if (isHere) clearInterval(comes);
    page.meh.hear({ tell: "media", file, comes: isHere ? { is: "here" } : { is: "coming", part, words: `${Math.floor(part * all)} of ${all} MB` } });
  }, 100);
  bringing.set(file, comes);
}

function settles(message: Posted) {
  if (message.call === "beginEdit") return page.meh.hear({ tell: "settled", about: "edit", message: message.message, ended: "done" });
  if (message.call === "moveMessage") return page.meh.hear({ tell: "settled", about: "place", message: message.message, ended: "done" });
  if (message.call === "interrupt") return page.meh.hear({ tell: "settled", about: "stop", message: null, ended: "done" });
  if (message.call === "editMessage" || message.call === "removeMessage" || message.call === "sendNow") page.meh.hear({ tell: "settled", about: "message", message: message.message, ended: "done" });
}

function waiting(): string[] {
  const [ids, held] = [new Set<string>(), new Set<string>()];
  for (const event of scene.events) {
    if (event.kind === "user_message" && event.queued) ids.add(event.id);
    if (event.kind === "message_held" && event.held) held.add(event.id);
    if (event.kind === "message_held" && !event.held) held.delete(event.id);
    if (event.kind === "delivered") event.messages.forEach((id) => ids.delete(id));
    if (event.kind === "message_removed") ids.delete(event.id);
  }
  return [...ids].filter((id) => !held.has(id));
}

function begin() {
  page.ipc = { postMessage: (message) => received(JSON.parse(message)) };
  page.meh.hear({ tell: "start", token, host: app, look, pace: 1, names });
  show(location.hash.slice(1) || "finished");
}
if (page.document.readyState === "complete" && page.meh) begin();
else page.addEventListener("load", begin);

const picker = find<HTMLSelectElement>("scene");
picker.append(...Object.keys(threads).map((name) => new Option(name, name, false, name === location.hash.slice(1))));
picker.onchange = () => show((location.hash = picker.value).slice(1) || picker.value);
find("theme").onclick = () => page.meh.hear({ tell: "look", look: (look = themes[(themes.indexOf(look) + 1) % themes.length]!) });
find("slow").onclick = ({ target }) => {
  slow = !slow;
  page.document.documentElement.style.setProperty("--pace", slow ? "5" : "1");
  (target as HTMLElement).textContent = slow ? "Real speed" : "Five times slower";
};
find("again").onclick = () => show(picker.value);
find("gap").onclick = () => {
  push({ kind: "note", text: "This one was skipped." }, true);
  push({ kind: "note", text: "So was this one." }, true);
  push({ kind: "note", text: "This one arrived, and the page asked for the others." });
};
find("float").onclick = () => {
  page.meh.hear({ tell: "inset", bottom: (covered = covered ? 0 : 110), joined: false });
  find("float").textContent = covered ? "No composer" : "Composer over it";
};
find("away").onclick = () => {
  page.meh.hear({ tell: "computer", name: (away = away ? null : "linux-02"), isOffline: away !== null, localHost: `${away ?? "desk"}.meh.localhost`, opensPorts: away === null });
  find("away").textContent = away ? "On this computer" : "On linux-02, offline";
};
find<HTMLInputElement>("reply").onkeydown = (event) => {
  if (event.key !== "Enter") return;
  page.meh.hear({ tell: "reply", text: find<HTMLInputElement>("reply").value });
};
