import type { FrameCommand, FrameEvent } from "../proto.ts";
import { MAX_MESSAGE_BYTES } from "./limits.ts";

type LoadedPage = { document: number; frame: HTMLIFrameElement; port: MessagePort | null };

const ipc = (window as unknown as { ipc: { postMessage(message: string): void } }).ipc;
let token = "";
let loaded: LoadedPage | null = null;

const send = (event: FrameEvent) => ipc.postMessage(JSON.stringify({ token, ...event }));

function unload() {
  loaded?.port?.close();
  loaded?.frame.remove();
  loaded = null;
}

function load(documentId: number, url: string, title: string) {
  unload();
  const frame = document.createElement("iframe");
  frame.title = title;
  frame.setAttribute("sandbox", "allow-scripts");
  frame.referrerPolicy = "no-referrer";
  frame.src = url;
  loaded = { document: documentId, frame, port: null };
  document.body.append(frame);
}

function receive(command: FrameCommand) {
  switch (command.type) {
    case "start":
      token = command.token;
      break;
    case "set_theme":
      document.documentElement.style.colorScheme = command.theme;
      document.documentElement.style.background = command.background;
      break;
    case "load":
      load(command.document, command.url, command.title);
      break;
    case "unload":
      unload();
      break;
    case "focus":
      loaded?.frame.focus();
      break;
    case "post":
      if (loaded?.document === command.document) loaded.port?.postMessage(command.message);
  }
}

addEventListener("message", ({ source, data, ports }: MessageEvent<unknown>) => {
  if (!loaded || source !== loaded.frame.contentWindow || typeof data !== "object" || data === null) return;
  const { document: from } = loaded;
  if ("left" in data) return send({ type: "navigated_away", document: from });
  const [port] = ports;
  if (!("view" in data) || !port || loaded.port) return;
  loaded.port = port;
  port.onmessage = ({ data }) => {
    if (typeof data === "string" && data.length <= MAX_MESSAGE_BYTES) send({ type: "message", document: from, message: data });
  };
  send({ type: "loaded", document: from });
});

Object.defineProperty(window, "meh", { value: { receive } });
ipc.postMessage(JSON.stringify({ type: "ready", key: location.hash.slice(1) }));
