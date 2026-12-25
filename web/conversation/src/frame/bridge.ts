import type { PageEvent, PageRequest, Theme } from "../proto.ts";
import { MAX_MESSAGE_BYTES, MAX_STATE_BYTES } from "./limits.ts";

type Json = unknown;
type Target = { at?: Json; replace?: boolean; thread?: string; link?: string };
type RenderContext = { at?: Json; data: Json; threads?: Json; theme: Theme };
type Pending = { resolve(result: Json): void; reject(error: Error): void };

const STATE_INTERVAL_MS = 100;
const NEEDS_ACTIVATION = "It needs a click or a key";
const MODIFIER_KEY = /^(?:Shift|Control|Alt|Meta|CapsLock)$/;
const EDITING_KEY = /^(?:[acvxyz]|Insert|Delete|Backspace|Home|End|Arrow.+)$/i;
const REPORTED_KEY_UP = /^(?:Escape|i|Control|Meta)$/i;

const root = document.documentElement;
const { port1: port, port2: remotePort } = new MessageChannel();
parent.postMessage({ view: 1 }, "*", [remotePort]);
const post = (request: PageRequest) => port.postMessage(JSON.stringify(request));

const pending = new Map<number, Pending>();
let lastId = 0;

const hasActivation = () => navigator.userActivation?.isActive === true;
const request = (method: string, create: (id: number) => PageRequest, needsActivation = false): Promise<Json> =>
  new Promise((resolve, reject) => {
    const fail = (error: Error) => {
      console.error(`meh.${method}: ${error.message}`);
      reject(error);
    };
    if (needsActivation && !hasActivation()) return fail(new Error(NEEDS_ACTIVATION));
    const id = ++lastId;
    const message = create(id);
    if (JSON.stringify(message).length > MAX_MESSAGE_BYTES) return fail(new Error("That's too big"));
    flushState();
    pending.set(id, { resolve, reject: fail });
    post(message);
  });

const stateElement = document.querySelector<HTMLMetaElement>('meta[name="meh-state"]');
let state = stateElement?.content;
let isStateSent = true;
let stateTimer: ReturnType<typeof setTimeout> | undefined;
stateElement?.remove();

const flushState = () => {
  if (isStateSent) return;
  isStateSent = true;
  post({ type: "set_state", ...(state !== undefined && { value: JSON.parse(state) }) });
};
const scheduleState = () => {
  if (stateTimer !== undefined) return;
  flushState();
  stateTimer = setTimeout(() => {
    stateTimer = undefined;
    if (!isStateSent) scheduleState();
  }, STATE_INTERVAL_MS);
};

let theme = (root.dataset["theme"] ?? "dark") as Theme;
let onRender: ((context: RenderContext) => void) | undefined;
let context: Omit<RenderContext, "theme"> | undefined;
const render = () => {
  if (onRender && context) onRender({ ...context, theme });
};

const settle = (id: number, finish: (call: Pending) => void) => {
  const call = pending.get(id);
  pending.delete(id);
  if (call) finish(call);
};
const receive = (event: PageEvent) => {
  switch (event.type) {
    case "render": {
      const { type: _, ...rest } = event;
      context = rest;
      return render();
    }
    case "theme_changed":
      theme = event.theme;
      root.dataset["theme"] = theme;
      root.style.setProperty("color-scheme", theme);
      for (const [name, value] of Object.entries(event.style)) root.style.setProperty(name, value!);
      return render();
    case "resolved":
      return settle(event.id, (call) => call.resolve(event.result));
    case "rejected":
      return settle(event.id, (call) => call.reject(new Error(event.reason)));
  }
};
port.onmessage = ({ data }: MessageEvent<string>) => receive(JSON.parse(data));

addEventListener("pointerdown", ({ isPrimary }) => isPrimary && post({ type: "pointer_down" }), { capture: true, passive: true });

const isTyping = () => {
  const field = document.activeElement;
  return field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement || (field instanceof HTMLElement && field.isContentEditable);
};
addEventListener("keydown", (event) => {
  const { key, ctrlKey: ctrl, metaKey: meta, altKey: alt, shiftKey: shift } = event;
  if (event.defaultPrevented || event.isComposing || MODIFIER_KEY.test(key)) return;
  const isShortcut = ctrl || meta || (alt && !isTyping());
  const belongsToApp = isShortcut ? alt || !EDITING_KEY.test(key) : key === "Escape" || key === "F11";
  if (!belongsToApp) return;
  event.preventDefault();
  post({ type: "key_down", key, ctrl, meta, alt, shift });
});
addEventListener("keyup", ({ key }) => REPORTED_KEY_UP.test(key) && post({ type: "key_up", key }), { capture: true });

const openTarget = ({ at, replace, thread, link }: Target) => {
  if (thread !== undefined) return { kind: "thread" as const, thread };
  if (link !== undefined) return { kind: "link" as const, link };
  return { kind: "at" as const, at, replace: replace === true };
};

const meh = {
  on_render(listener: (context: RenderContext) => void) {
    onRender = listener;
    render();
  },
  open: (target: Target) => request("open", (id) => ({ type: "open", id, target: openTarget(target) }), target.thread !== undefined || target.link !== undefined),
  run_action: (name: string, { about, confirm }: { about?: Json; confirm?: string } = {}) =>
    request("run_action", (id) => ({ type: "run_action", id, name, about, ...(confirm && { confirm }), user_activation: hasActivation() }), !!confirm),
  thread_details: (thread: string) => request("thread_details", (id) => ({ type: "thread_details", id, thread })),
  set_state(value: Json) {
    const text = JSON.stringify(value) as string | undefined;
    if (text !== undefined && text.length > MAX_STATE_BYTES) throw new Error("meh.set_state: It can have 4 KB at most");
    if (text === state) return;
    state = text;
    isStateSent = false;
    scheduleState();
  },
  get state() {
    return state === undefined ? undefined : JSON.parse(state);
  },
};
Object.assign(window, { meh });
