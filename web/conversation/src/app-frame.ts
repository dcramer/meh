// An MCP App, or plain HTML, in a frame of its own (IA4-IA6, IA10).
//
// The frame is sandboxed without `allow-same-origin`, so it has an origin nothing else
// shares, and it only gets out through the messages handled here.

import type { AppReply, BlockRef, Call, Capabilities, Theme } from "./bridge.ts";
import { el } from "./dom.ts";
import { target } from "./markdown.ts";
import type { Block } from "./proto.ts";

const PROTOCOL = "2026-01-26";
const HEIGHT = { least: 40, first: 240, most: 640 };
/** Scrolling past shouldn't restart an app. */
const LINGER_MS = 1000;
const MOST_CALLS = 8;
const MOST_BYTES = 1024 * 1024;

type AppMethod = Extract<Call, { call: "app" }>["method"];

export interface AppHost {
  readonly theme: Theme;
  readonly capabilities: Capabilities;
  /** This page is one app or file, and it gets all the room there is (IA8). */
  readonly whole: boolean;
  frameUrl(ref: BlockRef): string | null;
  callApp(ref: BlockRef, method: AppMethod, params: unknown): Promise<AppReply>;
  openLink(url: string): void;
  openPanel(ref: BlockRef): void;
}

type Message = { id?: unknown; method?: unknown; params?: unknown };

export class AppFrames {
  #host: AppHost;
  #frames = new Map<Element, AppFrame>();
  #seen: IntersectionObserver;

  constructor(host: AppHost) {
    this.#host = host;
    this.#seen = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) this.#frames.get(entry.target)?.seen(entry.isIntersecting);
      },
      { rootMargin: "100px 0px" },
    );
    window.addEventListener("message", (event) => {
      // Who sent it decides, never what it says. A sandboxed frame's origin is just "null".
      for (const frame of this.#frames.values()) {
        if (frame.owns(event.source)) frame.receive(event.data);
      }
    });
  }

  create(block: Extract<Block, { type: "app" | "resource" }>, ref: BlockRef): HTMLElement {
    const frame = new AppFrame(this.#host, block, ref);
    this.#frames.set(frame.el, frame);
    this.#seen.observe(frame.el);
    return frame.el;
  }

  /** The theme or the device changed. */
  changed() {
    for (const frame of this.#frames.values()) frame.changed();
  }

  clear() {
    for (const [node, frame] of this.#frames) {
      this.#seen.unobserve(node);
      frame.stop();
    }
    this.#frames.clear();
  }
}

class AppFrame {
  readonly el: HTMLElement;
  #host: AppHost;
  #app: Extract<Block, { type: "app" }> | null;
  #ref: BlockRef;
  #stage: HTMLElement;
  #ask = el("div", { class: "ask-app", hidden: true });
  #frame: HTMLIFrameElement | null = null;
  #leaving: ReturnType<typeof setTimeout> | undefined;
  #ready = false;
  #calls = 0;

  constructor(host: AppHost, block: Extract<Block, { type: "app" | "resource" }>, ref: BlockRef) {
    this.#host = host;
    this.#app = block.type === "app" ? block : null;
    this.#ref = ref;
    this.#stage = el("div", { class: "stage" });
    if (!host.whole) this.#stage.style.height = `${HEIGHT.first}px`;
    this.el = el("div", { class: "frame" }, this.#stage, this.#ask);
    this.#still();
  }

  owns(source: MessageEventSource | null): boolean {
    return source !== null && source === this.#frame?.contentWindow;
  }

  /** Only apps on screen run (IA10). */
  seen(visible: boolean) {
    clearTimeout(this.#leaving);
    if (visible) this.#start();
    else if (this.#frame) this.#leaving = setTimeout(() => this.#leave(), LINGER_MS);
  }

  #start() {
    if (this.#frame) return;
    const url = this.#host.frameUrl(this.#ref);
    if (!url) return this.#still("Apps can't run here. Open it on another device.");
    const frame = el("iframe", { title: this.#app ? `App from ${this.#app.server}` : "Preview" });
    frame.setAttribute("sandbox", "allow-scripts allow-forms");
    frame.referrerPolicy = "no-referrer";
    frame.src = url;
    this.#frame = frame;
    this.#ready = false;
    this.#stage.replaceChildren(frame);
  }

  /** Gives the app a moment to put its things away, as the protocol asks. */
  #leave() {
    if (!this.#ready) return this.stop();
    this.#post({ id: "teardown", method: "ui/resource-teardown", params: {} });
    this.#leaving = setTimeout(() => this.stop(), 500);
  }

  stop() {
    clearTimeout(this.#leaving);
    this.#frame = null;
    this.#ready = false;
    this.#settle?.(false);
    this.#still();
  }

  /** What's there while it isn't running. The frame's own pixels can't be read from here. */
  #still(say?: string) {
    const result = this.#app?.result as { content?: { type?: string; text?: string }[] } | null | undefined;
    const text = Array.isArray(result?.content) ? result.content.find((item) => item?.type === "text")?.text : undefined;
    const words = say ?? (typeof text === "string" ? text.slice(0, 600) : "");
    this.#stage.replaceChildren(el("p", { class: "still" }, words));
  }

  changed() {
    if (this.#ready) this.#post({ method: "ui/notifications/host-context-changed", params: this.#context() });
  }

  #context() {
    const { clientWidth: width, clientHeight: height } = this.#stage;
    return {
      theme: this.#host.theme,
      displayMode: this.#mode,
      availableDisplayModes: ["inline", "fullscreen"],
      containerDimensions: this.#host.whole ? { width, height } : { width, maxHeight: HEIGHT.most },
      platform: this.#host.capabilities.device === "phone" ? "mobile" : "desktop",
    };
  }

  get #mode() {
    return this.#host.whole ? "fullscreen" : "inline";
  }

  #post(message: object) {
    // The frame's origin is opaque, so there is no name to address it by.
    this.#frame?.contentWindow?.postMessage({ jsonrpc: "2.0", ...message }, "*");
  }

  receive(data: unknown) {
    if (!this.#app || typeof data !== "object" || data === null) return;
    const { id, method, params } = data as Message;
    if (method === undefined) {
      if (id === "teardown") this.stop();
      return;
    }
    if (typeof method !== "string") return;
    if (id === undefined) return this.#notified(method, params);
    if (typeof id !== "string" && typeof id !== "number") return;
    const frame = this.#frame;
    void this.#request(method, params).then((reply) => {
      if (frame !== this.#frame) return;
      if ("result" in reply) this.#post({ id, result: reply.result });
      else this.#post({ id, error: { code: reply.code ?? -32000, message: reply.error } });
    });
  }

  #notified(method: string, params: unknown) {
    if (method === "ui/notifications/size-changed") {
      const height = (params as { height?: unknown } | undefined)?.height;
      if (typeof height !== "number" || !Number.isFinite(height) || this.#host.whole) return;
      this.#stage.style.height = `${Math.min(Math.max(Math.ceil(height), HEIGHT.least), HEIGHT.most)}px`;
    }
    if (method === "ui/notifications/initialized" && !this.#ready) {
      this.#ready = true;
      this.#post({ method: "ui/notifications/tool-input", params: { arguments: this.#app!.input ?? {} } });
      this.#post({ method: "ui/notifications/tool-result", params: this.#app!.result ?? { content: [] } });
    }
  }

  async #request(method: string, params: unknown): Promise<{ result: unknown } | { error: string; code?: number }> {
    const failed = { result: { isError: true } };
    switch (method) {
      case "ui/initialize":
        return {
          result: {
            protocolVersion: PROTOCOL,
            hostInfo: { name: "meh", version: "1" },
            hostCapabilities: {
              openLinks: {},
              serverTools: {},
              serverResources: {},
              message: { text: {} },
              updateModelContext: { text: {}, structuredContent: {} },
            },
            hostContext: this.#context(),
          },
        };
      case "ping":
        return { result: {} };
      case "ui/open-link": {
        const url = (params as { url?: unknown } | undefined)?.url;
        const to = typeof url === "string" ? target(url) : null;
        if (!to || !("url" in to)) return failed;
        if (!(await this.#confirm(["Open ", el("span", { class: "address" }, to.url), "?"], "Open link", "Don't open"))) return failed;
        this.#host.openLink(to.url);
        return { result: {} };
      }
      case "ui/request-display-mode": {
        const mode = (params as { mode?: unknown } | undefined)?.mode;
        if (mode === "fullscreen" && !this.#host.whole && this.#clicked()) this.#host.openPanel(this.#ref);
        // It is a second copy that opens large. This one stays where it is.
        return { result: { mode: this.#mode } };
      }
      case "ui/message": {
        const said = messageText(params);
        if (!said) return failed;
        // It will read as if you wrote it, so it needs your click, inside the app or here.
        const asked = ["Send this as your message? “", el("span", { class: "address" }, said), "”"];
        if (!this.#clicked() && !(await this.#confirm(asked, "Send it", "Don't send"))) return failed;
        return this.#forward(method, { role: "user", content: [{ type: "text", text: said }] });
      }
      case "tools/call":
      case "resources/read":
      case "ui/update-model-context":
        return this.#forward(method, params);
      default:
        return { error: `meh doesn't support ${method.slice(0, 80)}.`, code: -32601 };
    }
  }

  async #forward(method: AppMethod, params: unknown): Promise<{ result: unknown } | { error: string }> {
    if (this.#calls >= MOST_CALLS) return { error: "Too many calls at once." };
    let size: number;
    try {
      size = JSON.stringify(params ?? null).length;
    } catch {
      return { error: "That isn't JSON." };
    }
    if (size > MOST_BYTES) return { error: "That's too large to send." };
    this.#calls++;
    try {
      return await this.#host.callApp(this.#ref, method, params ?? null);
    } finally {
      this.#calls--;
    }
  }

  /** Whether the last thing you clicked was in this app, a moment ago. */
  #clicked(): boolean {
    return document.activeElement === this.#frame && (navigator.userActivation?.isActive ?? false);
  }

  #settle: ((yes: boolean) => void) | null = null;

  /** One question at a time. An app that asks again meanwhile is told no. */
  #confirm(question: (Node | string)[], yes: string, no: string): Promise<boolean> {
    if (this.#settle) return Promise.resolve(false);
    return new Promise((resolve) => {
      this.#settle = (answer) => {
        this.#settle = null;
        this.#ask.hidden = true;
        this.#ask.replaceChildren();
        resolve(answer);
      };
      this.#ask.replaceChildren(
        el("p", {}, ...question),
        el("button", { class: "button main", onclick: () => this.#settle?.(true) }, yes),
        el("button", { class: "button", onclick: () => this.#settle?.(false) }, no),
      );
      this.#ask.hidden = false;
    });
  }
}

function messageText(params: unknown): string {
  const content = (params as { content?: unknown } | undefined)?.content;
  if (!Array.isArray(content)) return "";
  return content
    .flatMap((item) => (item?.type === "text" && typeof item.text === "string" ? [item.text] : []))
    .join("\n")
    .trim()
    .slice(0, 10_000);
}
