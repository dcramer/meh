import type { FrameHears, FrameSays } from "../proto.ts";
import { LONGEST_MESSAGE } from "./limits.ts";

type Shown = { number: number; frame: HTMLIFrameElement; port: MessagePort | null };

const ipc = (window as unknown as { ipc: { postMessage(said: string): void } }).ipc;
let token = "";
let shown: Shown | null = null;

const say = (said: FrameSays) => ipc.postMessage(JSON.stringify({ token, ...said }));

function leaves() {
  shown?.port?.close();
  shown?.frame.remove();
  shown = null;
}

function shows(number: number, at: string, title: string) {
  leaves();
  const frame = document.createElement("iframe");
  frame.title = title;
  frame.setAttribute("sandbox", "allow-scripts");
  frame.referrerPolicy = "no-referrer";
  frame.src = at;
  shown = { number, frame, port: null };
  document.body.append(frame);
}

function hears(tell: FrameHears) {
  switch (tell.tell) {
    case "start":
      token = tell.token;
      break;
    case "looks":
      document.documentElement.style.colorScheme = tell.theme;
      document.documentElement.style.background = tell.ground;
      break;
    case "shows":
      shows(tell.number, tell.at, tell.title);
      break;
    case "leaves":
      leaves();
      break;
    case "focuses":
      shown?.frame.focus();
      break;
    case "passes":
      if (shown?.number === tell.number) shown.port?.postMessage(tell.said);
  }
}

addEventListener("message", ({ source, data, ports }: MessageEvent<unknown>) => {
  if (!shown || source !== shown.frame.contentWindow || typeof data !== "object" || data === null) return;
  const { number } = shown;
  if ("left" in data) return say({ call: "left", number });
  const [port] = ports;
  if (!("view" in data) || !port || shown.port) return;
  shown.port = port;
  port.onmessage = ({ data }) => {
    if (typeof data === "string" && data.length <= LONGEST_MESSAGE) say({ call: "said", number, said: data });
  };
  say({ call: "began", number });
});

Object.defineProperty(window, "meh", { value: { hear: hears } });
ipc.postMessage(JSON.stringify({ call: "ready", key: location.hash.slice(1) }));
