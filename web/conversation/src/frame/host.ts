import type { FrameCommand, FrameEvent } from "../proto.ts";
import { MAX_FRAME_MESSAGE_BYTES } from "./limits.ts";

type LoadedPage = {
  document: number;
  frame: HTMLIFrameElement;
  port: MessagePort | null;
  readyTimer: number | null;
  queued: string[];
};

const MAX_PENDING_QUEUED_REQUESTS = 64;
const SWAP_READY_TIMEOUT_MS = 1500;
const encoder = new TextEncoder();
const ipc = (window as unknown as { ipc: { postMessage(message: string): void } }).ipc;
let token = "";
let maxMessageBytes = MAX_FRAME_MESSAGE_BYTES;
let loaded: LoadedPage | null = null;
let pending: LoadedPage | null = null;

const hasActivation = () => navigator.userActivation?.isActive === true;
const send = (event: FrameEvent) => ipc.postMessage(JSON.stringify({ token, ...event }));

function removePage(page: LoadedPage | null) {
  if (!page) return;
  if (page.readyTimer !== null) {
    clearTimeout(page.readyTimer);
    page.readyTimer = null;
  }
  page.port?.close();
  page.frame.remove();
}

function unload() {
  removePage(pending);
  pending = null;
  removePage(loaded);
  loaded = null;
}

function makeFrame(url: string, title: string, isPending: boolean, allowForms: boolean): HTMLIFrameElement {
  const frame = document.createElement("iframe");
  frame.title = title;
  frame.setAttribute("sandbox", allowForms ? "allow-scripts allow-forms" : "allow-scripts");
  frame.referrerPolicy = "no-referrer";
  if (isPending) frame.setAttribute("data-pending", "");
  frame.src = url;
  return frame;
}

function promotePending(incoming: LoadedPage) {
  if (pending !== incoming || !incoming.port) return;
  if (incoming.readyTimer !== null) {
    clearTimeout(incoming.readyTimer);
    incoming.readyTimer = null;
  }
  incoming.frame.removeAttribute("data-pending");
  removePage(loaded);
  loaded = incoming;
  pending = null;
  send({ type: "loaded", document: incoming.document });
  const queued = incoming.queued.splice(0);
  for (const message of queued) {
    if (loaded !== incoming) break;
    send({ type: "message", document: incoming.document, message, user_activation: false });
  }
}

function load(documentId: number, url: string, title: string, swap: boolean, allowForms: boolean) {
  if (swap && loaded?.port) {
    removePage(pending);
    const frame = makeFrame(url, title, true, allowForms);
    pending = { document: documentId, frame, port: null, readyTimer: null, queued: [] };
    document.body.append(frame);
    return;
  }
  unload();
  const frame = makeFrame(url, title, false, allowForms);
  loaded = { document: documentId, frame, port: null, readyTimer: null, queued: [] };
  document.body.append(frame);
}

function receive(command: FrameCommand) {
  switch (command.type) {
    case "start":
      token = command.token;
      maxMessageBytes =
        typeof command.max_message_bytes === "number" && command.max_message_bytes > 0
          ? Math.min(command.max_message_bytes, MAX_FRAME_MESSAGE_BYTES)
          : MAX_FRAME_MESSAGE_BYTES;
      break;
    case "set_theme":
      document.documentElement.style.colorScheme = command.theme;
      document.documentElement.style.background = command.background;
      break;
    case "load":
      load(command.document, command.url, command.title, command.swap === true, command.allow_forms === true);
      break;
    case "set_covered":
      document.documentElement.toggleAttribute("data-covered", command.is_covered);
      if (command.is_covered && command.scrim) {
        document.documentElement.style.setProperty("--meh-cover-scrim", command.scrim);
        document.documentElement.setAttribute("data-dimmed", "");
      } else {
        document.documentElement.removeAttribute("data-dimmed");
        document.documentElement.style.removeProperty("--meh-cover-scrim");
      }
      break;
    case "focus":
      loaded?.frame.focus();
      break;
    case "post":
      if (loaded?.document === command.document) loaded.port?.postMessage(command.message);
      else if (pending?.document === command.document) pending.port?.postMessage(command.message);
  }
}

addEventListener("message", ({ source, data, ports }: MessageEvent<unknown>) => {
  if (typeof data !== "object" || data === null) return;
  if (pending && source === pending.frame.contentWindow) {
    const incoming = pending;
    if ("left" in data) {
      removePage(pending);
      pending = null;
      return send({ type: "navigated_away", document: incoming.document });
    }
    if ("ready" in data) {
      if (incoming.port) promotePending(incoming);
      return;
    }
    if ("request" in data) {
      const { request: message } = data;
      if (
        !incoming.port ||
        typeof message !== "string" ||
        encoder.encode(message).length > maxMessageBytes ||
        incoming.queued.length >= MAX_PENDING_QUEUED_REQUESTS
      ) {
        return;
      }
      incoming.queued.push(message);
      return;
    }
    const [port] = ports;
    if (!("view" in data) || !port || incoming.port) return;
    incoming.port = port;
    incoming.readyTimer = window.setTimeout(() => promotePending(incoming), SWAP_READY_TIMEOUT_MS);
    return;
  }
  if (!loaded || source !== loaded.frame.contentWindow) return;
  const { document: from } = loaded;
  if ("left" in data) return send({ type: "navigated_away", document: from });
  if ("request" in data) {
    const { request: message } = data;
    if (!loaded.port || typeof message !== "string" || encoder.encode(message).length > maxMessageBytes) return;
    return send({ type: "message", document: from, message, user_activation: hasActivation() });
  }
  const [port] = ports;
  if (!("view" in data) || !port || loaded.port) return;
  loaded.port = port;
  send({ type: "loaded", document: from });
});

addEventListener("pointerdown", ({ isTrusted }) => {
  if (isTrusted && document.documentElement.hasAttribute("data-covered")) send({ type: "cover_pressed" });
});

Object.defineProperty(window, "meh", { value: { receive } });
ipc.postMessage(JSON.stringify({ type: "ready", key: location.hash.slice(1) }));
