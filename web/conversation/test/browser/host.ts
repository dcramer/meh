import type { Capabilities, Motion, Posted, Theme } from "../../src/bridge.ts";
import type { Event, EventKind, Summary } from "../../src/proto.ts";
import { inBrief } from "../../dev/brief.ts";
import { type Scene, names, scenes } from "../../dev/scenes.ts";
import { serve } from "../../dev/server.ts";
import { type Tab, launch } from "./chrome.ts";
import { WATCH } from "./rest.ts";

export const TOKEN = "the-token";

export async function start() {
  const server = await serve();
  const chrome = await launch();

  async function open(name: string, options: { before?: string; theme?: Theme; motion?: Motion; width?: number; height?: number; device?: Capabilities["device"]; edit?: (scene: Scene) => void } = {}) {
    const tab = await chrome.tab();
    if (options.device === "phone") await tab.isTouched();
    await tab.size(options.width ?? 1000, options.height ?? 900);
    await tab.inject(WATCH);
    await tab.inject(
      `window.posted = []; window.steps = {};
        window.heard = (said) => { posted.push(said); if (said.call === "needStep") setTimeout(() => meh.step(said.seq, steps[said.seq] ?? null)); };
        window.pwned = () => { window.wasPwned = true };
        window.ipc = { postMessage: (m) => (window === top ? window.heard(JSON.parse(m)) : top.postMessage({ stolen: m }, "*")) };
        if (window === top) addEventListener("message", (e) => { if (e.data?.stolen) window.posted.push(JSON.parse(e.data.stolen)) });`,
    );
    if (options.before) await tab.inject(options.before);
    await tab.send("Page.navigate", { url: `${server.url}conversation.html` });
    await tab.until("return window.posted?.some((m) => m.call === 'ready')");
    const scene = structuredClone(scenes(Date.now())[name]!);
    options.edit?.(scene);
    const steps = Object.fromEntries(scene.events.flatMap((event) => (event.kind === "step" ? [[event.seq, event]] : [])));
    scene.events = scene.events.map(inBrief);
    const capabilities: Capabilities = { device: options.device ?? "desktop", frames: server.frames };
    await tab.run(`Object.assign(window.steps, ${JSON.stringify(steps)});
      meh.start(${JSON.stringify({ token: TOKEN, theme: options.theme ?? "dark", motion: options.motion ?? "system", capabilities, names })});
      meh.pullRequest(${JSON.stringify(scene.thread)}, ${JSON.stringify(scene.card ?? null)});
      meh.subthreads(${JSON.stringify(scene.thread)}, ${JSON.stringify(scene.subthreads ?? {})});
      meh.held(${JSON.stringify(scene.thread)}, ${JSON.stringify(scene.held ?? null)});
      meh.load(${JSON.stringify(scene.thread)}, ${JSON.stringify(scene.summary)}, ${JSON.stringify(scene.events)});
      await document.fonts.ready;`);
    return { tab, scene };
  }

  return {
    server,
    open,
    async close() {
      server.close();
      await chrome.close();
    },
  };
}

export async function calls(tab: Tab): Promise<Extract<Posted, { token: string }>[]> {
  const all: Extract<Posted, { token: string }>[] = await tab.run(
    `return posted.filter((m) => m.token === ${JSON.stringify(TOKEN)})`,
  );
  return all.filter((said) => !["system", "entered", "state", "place", "drawn"].includes(said.call));
}

export const frame = "await new Promise(requestAnimationFrame); await new Promise(requestAnimationFrame);";

export function teller(tab: Tab, scene: { events: Event[]; summary: Summary }) {
  let seq = scene.events.length;
  return (kind: EventKind, change: Partial<Summary> = {}, laterMs = 0) =>
    tab.run(`meh.append(${JSON.stringify({ seq: ++seq, at_ms: Date.now() + laterMs, ...kind })}, ${JSON.stringify({ ...scene.summary, ...change, seq })}); ${frame}`);
}
