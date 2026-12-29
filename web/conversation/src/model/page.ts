import { CARD, DRAWN, PROTOCOL } from "../cards/protocol.ts";
import type { Look } from "../proto.ts";
import { wear } from "../apply-theme.ts";
import { Shown } from "./gltf-renderer.ts";

const root = document.documentElement;

const CANT_SHOW = "This model can't be shown. Save the file to open it elsewhere.";
const PLAY = "M4 2.5v11l9.5-5.5z";
const PAUSE = "M4 3h3v10H4zM9 3h3v10H9z";

function drawPlay(shown: Shown): HTMLButtonElement {
  const button = document.createElement("button");
  const shape = document.createElementNS("http://www.w3.org/2000/svg", "path");
  const icon = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  icon.setAttribute("viewBox", "0 0 16 16");
  icon.append(shape);
  button.append(icon);
  const say = () => {
    button.title = shown.isPlaying ? "Pause" : "Play";
    button.setAttribute("aria-label", button.title);
    shape.setAttribute("d", shown.isPlaying ? PAUSE : PLAY);
  };
  button.onclick = () => (shown.playOrPause(), say());
  say();
  return button;
}

function say(words: string) {
  const line = document.createElement("p");
  line.textContent = words;
  document.body.replaceChildren(line);
}

type Context = { look: Look; displayMode: string };
type Heard = { id?: number | string; method?: string; params?: unknown; result?: unknown };
type Read = { contents: { blob: ArrayBuffer }[] };

const waiting = new Map<number, (result: unknown) => void>();
let asked = 0;

const tell = (message: object) => parent.postMessage({ jsonrpc: "2.0", ...message }, "*");

const ask = <T>(method: string, params: object) =>
  new Promise<T>((done) => {
    waiting.set(++asked, done as (result: unknown) => void);
    tell({ id: asked, method, params });
  });

let currentShown: Shown | null = null;

async function show(file: ArrayBuffer, name: string, isWhole: boolean) {
  const drawer = Shown.drawer();
  if (!drawer) return say("This device can't draw 3D here. Save the file to open it elsewhere.");
  try {
    const shown = await Shown.of(file, drawer, { isWhole });
    currentShown = shown;
    shown.canvas.setAttribute("role", "img");
    shown.canvas.setAttribute("aria-label", name);
    document.body.append(shown.canvas, ...(shown.moves ? [drawPlay(shown)] : []));
    shown.fill(document.body);
  } catch (error) {
    console.error(error);
    say(CANT_SHOW);
  }
}

let isWhole = false;

async function given(result: { _meta: Record<string, { name: string; file: string }> }) {
  const { name, file: uri } = result._meta[CARD]!;
  const file = (await ask<Read | undefined>("resources/read", { uri }))?.contents[0]!.blob;
  if (file) await show(file, name, isWhole);
  else say(CANT_SHOW);
  requestAnimationFrame(() => requestAnimationFrame(() => tell({ method: DRAWN })));
}

addEventListener("message", ({ source, data }) => {
  if (source !== parent) return;
  const { id, method, params, result } = data as Heard;
  if (method === undefined) {
    waiting.get(id as number)?.(result);
    waiting.delete(id as number);
    return;
  }
  if (method === "ui/resource-teardown") tell({ id, result: {} });
  if (method === "ui/notifications/host-context-changed") wear(root, (params as Context).look);
  if (method === "ui/notifications/tool-result") void given(params as Parameters<typeof given>[0]);
  if ((method === "meh/reply-pick" || method === "meh/reply-hover") && typeof id === "string") {
    const { x, y } = (params ?? {}) as { x?: number; y?: number };
    const result =
      currentShown && typeof x === "number" && typeof y === "number"
        ? currentShown.pick(x, y, method === "meh/reply-pick")
        : null;
    tell({ id, result });
  }
});

addEventListener("DOMContentLoaded", async () => {
  const { hostContext } = await ask<{ hostContext: Context }>("ui/initialize", {
    protocolVersion: PROTOCOL,
    appInfo: { name: "3D model", version: "1" },
    appCapabilities: { experimental: { [CARD]: {} } },
  });
  wear(root, hostContext.look);
  isWhole = hostContext.displayMode === "fullscreen";
  tell({ method: "ui/notifications/initialized" });
});
