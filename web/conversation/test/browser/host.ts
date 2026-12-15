import type { Capabilities, Motion, Posted, Theme } from "../../src/bridge.ts";
import { type Scene, names, scenes } from "../../dev/scenes.ts";
import { serve } from "../../dev/server.ts";
import { type Tab, launch } from "./chrome.ts";

export const TOKEN = "the-token";

/** The page in a real browser, with this test as its native host. */
export async function start() {
  const server = await serve();
  const chrome = await launch();

  async function open(name: string, options: { theme?: Theme; motion?: Motion; width?: number; height?: number; edit?: (scene: Scene) => void } = {}) {
    const tab = await chrome.tab();
    await tab.size(options.width ?? 1000, options.height ?? 900);
    // Like wry's own script, and like WebKit this gives every frame a way to post.
    await tab.inject(
      `window.posted = []; window.pwned = () => { window.wasPwned = true };
        window.ipc = { postMessage: (m) => (window === top ? window.posted.push(JSON.parse(m)) : top.postMessage({ stolen: m }, "*")) };
        if (window === top) addEventListener("message", (e) => { if (e.data?.stolen) window.posted.push(JSON.parse(e.data.stolen)) });`,
    );
    await tab.send("Page.navigate", { url: `${server.url}conversation.html` });
    await tab.until("return window.posted?.some((m) => m.call === 'ready')");
    const scene = structuredClone(scenes(Date.now())[name]!);
    options.edit?.(scene);
    const capabilities: Capabilities = { device: "desktop", frames: server.frames };
    await tab.run(`meh.start(${JSON.stringify({ token: TOKEN, theme: options.theme ?? "dark", motion: options.motion ?? "system", capabilities, names })});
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

/**
 * What a host would act on: only calls that carry the token. Leaves out the one every thread
 * starts with, and the mouse coming in.
 */
export async function calls(tab: Tab): Promise<Extract<Posted, { token: string }>[]> {
  const all: Extract<Posted, { token: string }>[] = await tab.run(
    `return posted.filter((m) => m.token === ${JSON.stringify(TOKEN)})`,
  );
  return all.filter((said) => said.call !== "system" && said.call !== "entered");
}
