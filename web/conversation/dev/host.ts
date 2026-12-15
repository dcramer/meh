// A host in a plain page, so the conversation runs without mehd. It holds the page to the
// same rules a real one should: no token, no call.

import type { Capabilities, Posted, Theme } from "../src/bridge.ts";
import type { Event } from "../src/proto.ts";
import { type Scene, names, scenes } from "./scenes.ts";

const find = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const page = find<HTMLIFrameElement>("page").contentWindow as Window;
const token = crypto.randomUUID();
const threads = scenes(Date.now());
const capabilities: Capabilities = { device: "desktop", frames: `http://meh-app.localhost:${location.port}/` };
let theme: Theme = matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
let scene: Scene = threads.finished!;
let timer: ReturnType<typeof setInterval> | undefined;
let less = false;
let slow = false;

function show(name: string) {
  clearInterval(timer);
  scene = structuredClone(threads[name]!);
  page.meh.load(scene.thread, scene.summary, scene.events);
  const { live, then } = scene;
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

function push(kind: object, skip = false) {
  const event = { seq: scene.events.length + 1, at_ms: Date.now(), ...kind } as Event;
  scene.events.push(event);
  scene.summary.seq = event.seq;
  if (!skip) page.meh.append(event, scene.summary);
}

function received(message: Posted) {
  find("calls").prepend(`${JSON.stringify(message)}\n`);
  if (message.call === "ready" || message.token !== token || message.thread !== scene.thread) return;
  switch (message.call) {
    case "needEvents":
      for (const event of scene.events.slice(message.after)) page.meh.append(event, scene.summary);
      break;
    case "answer":
      Object.assign(scene.summary, { question: null, waiting_since_ms: null });
      push({ kind: "answered", id: message.question, answer: message.text, device: Object.keys(names.devices)[1] });
      break;
    case "dontResume":
      scene.summary.auto_resume = false;
      push({ kind: "paused", window: "", until_ms: scene.summary.paused_until_ms, auto_resume: false });
      break;
    case "app":
      page.meh.appReply(message.id, { result: { content: [{ type: "text", text: "The dev host did nothing." }] } });
  }
}

page.addEventListener("load", () => {
  page.ipc = { postMessage: (message) => received(JSON.parse(message)) };
  page.meh.start({ token, theme, motion: "system", capabilities, names });
  show(location.hash.slice(1) || "finished");
});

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
find<HTMLInputElement>("reply").onkeydown = (event) => {
  if (event.key !== "Enter") return;
  page.meh.reply(find<HTMLInputElement>("reply").value);
};
