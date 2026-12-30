import { after, afterEach } from "node:test";
import type { Posted } from "../../src/bridge.ts";
import { looks } from "../../dev/looks.ts";
import type { Comes, Event, EventKind, Platform, Summary, Tell, Widget } from "../../src/proto.ts";
import { addressOf, appOn } from "../../dev/apps.ts";
import { inBrief } from "../../dev/brief.ts";
import { type Scene, names, scenes, summaryAfter } from "../../dev/scenes.ts";
import { serve } from "../../dev/server.ts";
import { type Tab, launch } from "./chrome.ts";
import { WATCH } from "./rest.ts";

export const TOKEN = "the-token";
export const NOW = Date.now();

const STANDS_STILL = `{
  let now = ${NOW};
  Date.now = () => now;
  window.passes = (ms) => {
    now += ms;
    document.dispatchEvent(new Event("visibilitychange"));
  };
}`;

export const HURRIES = `{
  window.hurries = true;
  const real = window.setTimeout;
  window.setTimeout = (act, ms, ...more) => real(act, window.hurries && ms >= 10_000 ? 50 : ms, ...more);
}`;

const REFUSES_AS_ANDROID_DOES = `if (window === top) {
  const real = window.fetch;
  window.fetch = (from, ...given) => new URL(from, location.href).origin === location.origin ? Promise.reject(new TypeError("Android's web view can't fetch what's in the app")) : real(from, ...given);
}`;

export async function start() {
  const server = await serve();
  const chrome = await launch().catch((error) => {
    server.close();
    throw error;
  });

  async function open(name: string, options: { before?: string; theme?: keyof typeof looks; width?: number; height?: number; platform?: Platform; isOneBlock?: boolean; ticks?: boolean; picturesHere?: string[]; runsPages?: boolean; edit?: (scene: Scene) => void; servesEdited?: boolean } = {}) {
    const tab = await chrome.tab();
    if (options.platform === "mobile") await tab.isTouched();
    await tab.size(options.width ?? 1000, options.height ?? 900);
    await tab.inject(WATCH);
    if (!options.ticks) await tab.inject(STANDS_STILL);
    await tab.inject(
      `window.posted = []; window.steps = {}; window.widgets = {};
        window.heard = (said) => { posted.push(said); if (said.call === "needStep") setTimeout(() => meh.hear({ tell: "step", seq: said.seq, step: steps[said.seq] ?? null, ...(widgets[said.seq] ? { widget: widgets[said.seq] } : {}) })); if (said.call === "bringMedia") setTimeout(() => window.brings?.(said)); if (said.call === "frame") setTimeout(() => meh.hear({ tell: "frame", id: said.id, address: (${addressOf})(${JSON.stringify(server.frames)}, said.thread, said) })); };
        window.brings = ({ file }) => meh.hear({ tell: "media", file, comes: { is: file.includes("/cleared-") ? "cleared" : file.includes("/away-") ? "failed" : "here" } });
        window.pwned = () => { window.wasPwned = true };
        window.ipc = { postMessage: (m) => (window === top ? window.heard(JSON.parse(m)) : top.postMessage({ stolen: m }, "*")) };
        if (window === top) addEventListener("message", (e) => { if (e.data?.stolen) window.posted.push(JSON.parse(e.data.stolen)) });`,
    );
    await tab.inject(REFUSES_AS_ANDROID_DOES);
    if (options.before) await tab.inject(options.before);
    await tab.send("Page.navigate", { url: `${server.url}conversation.html` });
    await tab.until("return window.posted?.some((m) => m.call === 'ready')");
    const scene = structuredClone(scenes(NOW)[name]!);
    options.edit?.(scene);
    if (options.servesEdited) server.shows(structuredClone(scene));
    const steps = Object.fromEntries(scene.events.flatMap((event) => (event.kind === "step" ? [[event.seq, event]] : [])));
    scene.events = scene.events.map(inBrief);
    const app = { ...appOn(options.platform ?? "desktop"), runsPages: options.runsPages ?? true };
    const begins: Tell = { tell: "start", token: TOKEN, host: app, look: looks[options.theme ?? "meh_dark"], pace: 1, names, onPanel: false };
    await tab.run(`Object.assign(window.steps, ${JSON.stringify(steps)}); meh.hear(${JSON.stringify(begins)});`);
    if (options.isOneBlock) return { tab, scene, server };
    await tab.run(`meh.hear({ tell: "made", thread: ${JSON.stringify(scene.thread)}, made: ${JSON.stringify(scene.made ?? [])} });
      meh.hear({ tell: "screens", thread: ${JSON.stringify(scene.thread)}, open: ${JSON.stringify(scene.open ?? [])} });
      meh.hear({ tell: "subthreads", thread: ${JSON.stringify(scene.thread)}, now: ${JSON.stringify(scene.subthreads ?? {})} });
      meh.hear({ tell: "held", thread: ${JSON.stringify(scene.thread)}, held: ${JSON.stringify(scene.held ?? null)} });
      meh.hear({ tell: "permissions", thread: ${JSON.stringify(scene.thread)}, rows: ${JSON.stringify(scene.permissions ?? [])} });
      meh.hear({ tell: "awaitedSignIns", thread: ${JSON.stringify(scene.thread)}, rows: ${JSON.stringify(scene.awaitedSignIns ?? [])} });
      meh.hear({ tell: "automationFindings", thread: ${JSON.stringify(scene.thread)}, rows: ${JSON.stringify(scene.automationFindings ?? [])} });
      meh.hear({ tell: "load", thread: ${JSON.stringify(scene.thread)}, summary: ${JSON.stringify(scene.summary)}, events: ${JSON.stringify(scene.events)}, ...( ${JSON.stringify(scene.widgets ?? null)} ? { widgets: ${JSON.stringify(scene.widgets ?? null)} } : {} ), place: null, sending: [], picturesHere: ${JSON.stringify(options.picturesHere ?? [])} });
      await document.fonts.ready;`);
    return { tab, scene, server };
  }

  return {
    open,
    closeTabs: chrome.closeTabs,
    async close() {
      server.close();
      await chrome.close();
    },
  };
}

type Host = Awaited<ReturnType<typeof start>>;

export function hostForTests(): Pick<Host, "open"> {
  let started: Promise<Host> | undefined;
  afterEach(async () => (await started)?.closeTabs());
  after(async () => (await started)?.close());
  return {
    open: async (...given) => (await (started ??= start())).open(...given),
  };
}

export async function calls(tab: Tab): Promise<Extract<Posted, { token: string }>[]> {
  const all: Extract<Posted, { token: string }>[] = await tab.run(
    `return posted.filter((m) => m.token === ${JSON.stringify(TOKEN)})`,
  );
  return all.filter((said) => !["system", "entered", "place", "drawn", "mediaDrawn", "bringMedia", "leaveMedia", "frame", "leaveFrame"].includes(said.call));
}

export const frame = "await new Promise(requestAnimationFrame); await new Promise(requestAnimationFrame);";

export const said = <C extends string>(tab: Tab, call: C) =>
  tab.run<Extract<Posted, { call: C }>[]>(`return posted.filter((said) => said.call === ${JSON.stringify(call)})`);
export const comes = (tab: Tab, comes: Comes) =>
  tab.run(`const { file } = posted.findLast((said) => said.call === "bringMedia"); meh.hear({ tell: "media", file, comes: ${JSON.stringify(comes)} }); ${frame}`);

const CARD_PARTS = ".viewed, .stage, figcaption, .actions, .prose";
export const cardRects = (tab: Tab) => tab.run<object[]>(`return [...document.querySelectorAll(${JSON.stringify(CARD_PARTS)})].map((node) => node.getBoundingClientRect().toJSON())`);
export const isLive = "return !!document.querySelector('.viewed.live iframe')";

export function teller(tab: Tab, scene: { events: Event[]; summary: Summary }) {
  let summary = { ...scene.summary, seq: scene.events.length };
  return async (kind: EventKind, change: Partial<Summary> = {}, laterMs = 0, widget?: Widget) => {
    const now = await tab.run<number>("return Date.now()");
    const event: Event = { seq: summary.seq + 1, at_ms: now + laterMs, ...kind };
    summary = summaryAfter(summary, event);
    const sendWidget = widget ? `meh.hear({ tell: "widgets", widgets: { ${JSON.stringify(String(event.seq))}: ${JSON.stringify(widget)} } });` : "";
    return tab.run(`meh.hear({ tell: "append", event: ${JSON.stringify(event)}, summary: ${JSON.stringify({ ...summary, ...change })} }); ${sendWidget} ${frame}`);
  };
}
