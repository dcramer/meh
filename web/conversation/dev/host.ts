import type { Capabilities, Posted, Theme } from "../src/bridge.ts";
import type { Block, Event } from "../src/proto.ts";
import { inBrief } from "./brief.ts";
import { type Scene, names, scenes } from "./scenes.ts";
import { many, script } from "./script.ts";

const find = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const page = find<HTMLIFrameElement>("page").contentWindow as Window;
const token = crypto.randomUUID();
const threads: Record<string, Scene> = { ...scenes(Date.now()), script: many(3, Date.now()) };
const capabilities: Capabilities = { device: "desktop", frames: `http://meh-app.localhost:${location.port}/` };
let theme: Theme = matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
let scene: Scene = threads.finished!;
let timer: ReturnType<typeof setInterval> | undefined;
let less = false;
let slow = false;
let covered = 0;
let away: string | null = null;

function show(name: string) {
  clearInterval(timer);
  scene = structuredClone(threads[name]!);
  page.meh.pullRequest(scene.thread, scene.card ?? null);
  page.meh.subthreads(scene.thread, scene.subthreads ?? {});
  page.meh.held(scene.thread, scene.held ?? null);
  page.meh.load(scene.thread, scene.summary, scene.events.map(inBrief));
  const { live, then } = scene;
  if (name === "script") return play();
  if (then) {
    const next = () => {
      const [kind, change] = then.shift() ?? [];
      if (!kind) return clearInterval(timer);
      Object.assign(scene.summary, change);
      push(kind);
    };
    timer = setInterval(next, slow ? 3000 : 1200);
  }
  if (!live) return;
  let at = 0;
  timer = setInterval(() => {
    const append = live.text.slice(at, (at += 3));
    if (append) return page.meh.live({ live: "text", message: live.message, append });
    clearInterval(timer);
    push({ kind: "agent_message", id: live.message, content: [{ type: "text", text: live.text }] });
    scene.summary.running = false;
    push({ kind: "turn_finished", outcome: "finished", usage: scene.summary.usage });
  }, 30);
}

function play() {
  const told = script();
  timer = setInterval(() => {
    const next = told.shift();
    if (!next) return clearInterval(timer);
    if ("live" in next) return page.meh.live(next.live);
    scene.summary.running = next.event.kind !== "turn_finished";
    push(next.event);
  }, slow ? 400 : 60);
}

function push(kind: object, skip = false) {
  const event = { seq: scene.events.length + 1, at_ms: Date.now(), ...kind } as Event;
  scene.events.push(event);
  scene.summary.seq = event.seq;
  if (!skip) page.meh.append(inBrief(event), scene.summary);
}

function received(message: Posted) {
  find("calls").prepend(`${JSON.stringify(message)}\n`);
  if (message.call === "ready" || message.token !== token || message.thread !== scene.thread) return;
  switch (message.call) {
    case "needEvents":
      for (const event of scene.events.slice(message.after)) page.meh.append(inBrief(event), scene.summary);
      break;
    case "needStep": {
      const { seq } = message;
      const step = scene.events[seq - 1];
      setTimeout(() => page.meh.step(seq, step?.kind === "step" ? step : null), slow ? 1500 : 30);
      break;
    }
    case "answer":
      Object.assign(scene.summary, { question: null, waiting_since_ms: null });
      push({ kind: "answered", id: message.question, answer: message.text, device: Object.keys(names.devices)[1] });
      break;
    case "dontResume":
      scene.summary.auto_resume = false;
      push({ kind: "paused", window: "", until_ms: scene.summary.paused_until_ms, auto_resume: false, tries_again: scene.summary.tries_again });
      break;
    case "resume":
      push({ kind: "user_message", id: `resume ${scene.events.length}`, content: [{ type: "text", text: "Carry on where you left off." }], device: Object.keys(names.devices)[1], queued: false });
      push({ kind: "turn_started" });
      break;
    case "signIn":
      delete scene.summary.sign_in;
      push({ kind: "resumed" });
      break;
    case "editMessage": {
      const before = scene.events.findLast((event) => (event.kind === "user_message" || event.kind === "message_edited") && event.id === message.message) as { content: Block[] };
      const others = before.content.filter((block) => block.type !== "text");
      push({ kind: "message_edited", id: message.message, content: [...others, { type: "text", text: message.text }] });
      break;
    }
    case "removeMessage":
      push({ kind: "message_removed", id: message.message });
      break;
    case "moveMessage":
      push({ kind: "message_moved", id: message.message, before: message.before });
      break;
    case "stopAndSend":
      push({ kind: "turn_finished", outcome: "interrupted", usage: scene.summary.usage });
      push({ kind: "delivered", messages: waiting() });
      push({ kind: "turn_started" });
      break;
    case "cancelWait":
      push({ kind: "wait_over", id: message.wait, end: "cancelled", note: "You stopped it waiting." });
      break;
    case "app":
      page.meh.appReply(message.id, { result: { content: [{ type: "text", text: "The dev host did nothing." }] } });
  }
}

function waiting(): string[] {
  const ids = new Set<string>();
  for (const event of scene.events) {
    if (event.kind === "user_message" && event.queued) ids.add(event.id);
    if (event.kind === "delivered") event.messages.forEach((id) => ids.delete(id));
    if (event.kind === "message_removed") ids.delete(event.id);
  }
  return [...ids];
}

function begin() {
  page.ipc = { postMessage: (message) => received(JSON.parse(message)) };
  page.meh.start({ token, theme, motion: "system", capabilities, names });
  show(location.hash.slice(1) || "finished");
}
if (page.document.readyState === "complete" && page.meh) begin();
else page.addEventListener("load", begin);

const picker = find<HTMLSelectElement>("scene");
picker.append(...Object.keys(threads).map((name) => new Option(name, name, false, name === location.hash.slice(1))));
picker.onchange = () => show((location.hash = picker.value).slice(1) || picker.value);
find("theme").onclick = () => page.meh.theme((theme = theme === "dark" ? "light" : "dark"));
find("motion").onclick = ({ target }) => {
  less = !less;
  page.meh.motion(less ? "less" : "system");
  (target as HTMLElement).textContent = less ? "Full motion" : "Less motion";
};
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
  page.meh.inset((covered = covered ? 0 : 110));
  find("float").textContent = covered ? "No composer" : "Composer over it";
};
find("away").onclick = () => {
  page.meh.place((away = away ? null : "linux-02"));
  find("away").textContent = away ? "On this computer" : "On linux-02";
};
find<HTMLInputElement>("reply").onkeydown = (event) => {
  if (event.key !== "Enter") return;
  page.meh.reply(find<HTMLInputElement>("reply").value);
};
