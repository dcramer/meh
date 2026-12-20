import { el } from "./dom.ts";
import { target } from "./markdown.ts";
import { type Found, blobUrl, drawNotNow, look } from "./missing.ts";
import type { AppReply, Block, BlockRef, Call, Host, Look } from "./proto.ts";

const PROTOCOL = "2026-01-26";
const HEIGHT = { least: 40, first: 240, most: 640, mostShown: 2000 };
const LINGER_MS = 1000;
const READ_FIRST_MS = 500;
const MOST_CALLS = 8;
const MOST_BYTES = 1024 * 1024;

type AppMethod = Extract<Call, { call: "app" }>["method"];

export interface Around {
  readonly look: Look;
  readonly host: Host;
  readonly whole: boolean;
  frameUrl(ref: BlockRef): string | null;
  callApp(ref: BlockRef, method: AppMethod, params: unknown): Promise<AppReply>;
  openLink(url: string): void;
  openPanel(ref: BlockRef): void;
}

type Message = { id?: unknown; method?: unknown; params?: unknown };

export class AppFrames {
  #around: Around;
  #frames = new Map<Element, AppFrame>();
  #seen: IntersectionObserver;
  #heights = new Map<string, number>();

  constructor(around: Around) {
    this.#around = around;
    this.#seen = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) this.#frames.get(entry.target)?.seen(entry.isIntersecting);
      },
      { rootMargin: "100px 0px" },
    );
    window.addEventListener("message", (event) => {
      for (const frame of this.#frames.values()) {
        if (frame.owns(event.source)) frame.receive(event.data);
      }
    });
  }

  create(block: Extract<Block, { type: "app" | "resource" }>, ref: BlockRef, cleared: () => void): HTMLElement {
    const frame = new AppFrame(this.#around, block, ref, this.#heights, cleared);
    this.#frames.set(frame.el, frame);
    this.#seen.observe(frame.el);
    return frame.el;
  }

  release(from: Element) {
    for (const [node, frame] of this.#frames) {
      if (!from.contains(node)) continue;
      this.#seen.unobserve(node);
      frame.stop();
      this.#frames.delete(node);
    }
  }

  changed() {
    for (const frame of this.#frames.values()) frame.changed();
  }

  clear() {
    for (const [node, frame] of this.#frames) {
      this.#seen.unobserve(node);
      frame.stop();
    }
    this.#frames.clear();
    this.#heights.clear();
  }
}

class AppFrame {
  readonly el: HTMLElement;
  #around: Around;
  #app: Extract<Block, { type: "app" }> | null;
  #ref: BlockRef;
  #from: string | null;
  #cleared: () => void;
  #stage: HTMLElement;
  #ask = el("div", { class: "ask-app", hidden: true });
  #frame: HTMLIFrameElement | null = null;
  #leaving: ReturnType<typeof setTimeout> | undefined;
  #ready = false;
  #calls = 0;
  #isSeen = false;
  #heights: Map<string, number>;

  constructor(around: Around, block: Extract<Block, { type: "app" | "resource" }>, ref: BlockRef, heights: Map<string, number>, cleared: () => void) {
    this.#around = around;
    this.#heights = heights;
    this.#app = block.type === "app" ? block : null;
    this.#ref = ref;
    const data = block.type === "app" ? block.html : block.data;
    this.#from = "blob" in data ? blobUrl(data) : null;
    this.#cleared = cleared;
    this.#stage = el("div", { class: "stage" });
    if (!around.whole) this.#stage.style.height = `${heights.get(keyOf(ref)) ?? HEIGHT.first}px`;
    this.el = el("div", { class: "frame" }, this.#stage, this.#ask);
    this.#still();
  }

  owns(source: MessageEventSource | null): boolean {
    return source !== null && source === this.#frame?.contentWindow;
  }

  seen(visible: boolean) {
    clearTimeout(this.#leaving);
    this.#isSeen = visible;
    if (visible) this.#start();
    else if (this.#frame) this.#leaving = setTimeout(() => this.#leave(), LINGER_MS);
  }

  #start() {
    if (this.#frame) return;
    const url = this.#around.frameUrl(this.#ref);
    if (!url) return this.#still("Apps can't run here. Open it on another device.");
    if (this.#from) void look(this.#from, (found) => this.#show(url, found));
    else this.#show(url, "here");
  }

  #show(url: string, found: Found) {
    if (found === "cleared") return this.#cleared();
    if (found === "not now") return this.#stage.replaceChildren(el("p", { class: "still" }, ...drawNotNow(() => this.#start())));
    if (this.#frame || !this.#isSeen) return;
    const frame = el("iframe", { title: this.#app ? `App from ${this.#app.server}` : "Preview" });
    frame.setAttribute("sandbox", "allow-scripts allow-forms");
    frame.referrerPolicy = "no-referrer";
    frame.src = this.#app ? url : `${url}#${encodeURIComponent(JSON.stringify(this.#around.look))}`;
    if (!this.#app && !this.#around.whole) frame.style.height = `${HEIGHT.first}px`;
    this.#frame = frame;
    this.#ready = false;
    this.#stage.replaceChildren(frame);
  }

  #leave() {
    if (!this.#ready) return this.stop();
    this.#post({ id: "teardown", method: "ui/resource-teardown", params: {} });
    this.#leaving = setTimeout(() => this.stop(), 500);
  }

  stop() {
    clearTimeout(this.#leaving);
    this.#isSeen = false;
    this.#frame = null;
    this.#ready = false;
    this.#settle?.(false);
    this.#still();
  }

  #still(say?: string) {
    const result = this.#app?.result as { content?: { type?: string; text?: string }[] } | null | undefined;
    const text = Array.isArray(result?.content) ? result.content.find((item) => item?.type === "text")?.text : undefined;
    const words = say ?? (typeof text === "string" ? text.slice(0, 600) : "");
    this.#stage.replaceChildren(el("p", { class: "still" }, words));
  }

  changed() {
    if (this.#ready || !this.#app) this.#post({ method: "ui/notifications/host-context-changed", params: this.#context() });
  }

  #context() {
    const { clientWidth: width, clientHeight: height } = this.#stage;
    return {
      theme: this.#around.look.isDark ? "dark" : "light",
      ...(this.#app ? {} : { look: this.#around.look }),
      displayMode: this.#mode,
      availableDisplayModes: this.#around.host.hasPanel ? ["inline", "fullscreen"] : ["inline"],
      containerDimensions: this.#around.whole ? { width, height } : { width, maxHeight: HEIGHT.most },
      platform: this.#around.host.platform,
    };
  }

  get #mode() {
    return this.#around.whole ? "fullscreen" : "inline";
  }

  #post(message: object) {
    this.#frame?.contentWindow?.postMessage({ jsonrpc: "2.0", ...message }, "*");
  }

  receive(data: unknown) {
    if (typeof data !== "object" || data === null) return;
    const { id, method, params } = data as Message;
    if (!this.#app) {
      if (method === "ui/notifications/size-changed") this.#sized(params, HEIGHT.mostShown);
      return;
    }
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

  #sized(params: unknown, most: number) {
    const height = (params as { height?: unknown } | undefined)?.height;
    if (typeof height !== "number" || !Number.isFinite(height) || this.#around.whole || this.#settle) return;
    const tall = Math.min(Math.max(Math.ceil(height), HEIGHT.least), most);
    this.#stage.style.height = `${tall}px`;
    this.#frame?.style.removeProperty("height");
    this.#heights.set(keyOf(this.#ref), tall);
  }

  #notified(method: string, params: unknown) {
    if (method === "ui/notifications/size-changed") this.#sized(params, HEIGHT.most);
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
        this.#around.openLink(to.url);
        return { result: {} };
      }
      case "ui/request-display-mode": {
        const mode = (params as { mode?: unknown } | undefined)?.mode;
        if (mode === "fullscreen" && this.#around.host.hasPanel && !this.#around.whole && this.#clicked()) this.#around.openPanel(this.#ref);
        return { result: { mode: this.#mode } };
      }
      case "ui/message": {
        const said = messageText(params);
        if (!said) return failed;
        const asked = ["Send this as your message? “", el("span", { class: "address" }, said), "”"];
        if (!(await this.#confirm(asked, "Send it", "Don't send"))) return failed;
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
      return await this.#around.callApp(this.#ref, method, params ?? null);
    } finally {
      this.#calls--;
    }
  }

  #clicked(): boolean {
    return document.activeElement === this.#frame && (navigator.userActivation?.isActive ?? false);
  }

  #settle: ((yes: boolean) => void) | null = null;

  #confirm(question: (Node | string)[], yes: string, no: string): Promise<boolean> {
    if (this.#settle) return Promise.resolve(false);
    return new Promise((resolve) => {
      const buttons = [
        el("button", { class: "button main", onclick: () => this.#settle?.(true) }, yes),
        el("button", { class: "button", onclick: () => this.#settle?.(false) }, no),
      ];
      buttons.forEach((button) => (button.disabled = true));
      const wait = setTimeout(() => buttons.forEach((button) => (button.disabled = false)), READ_FIRST_MS);
      this.#settle = (answer) => {
        clearTimeout(wait);
        this.#settle = null;
        this.#ask.hidden = true;
        this.#ask.replaceChildren();
        resolve(answer);
      };
      this.#ask.replaceChildren(el("p", {}, ...question), ...buttons);
      this.#ask.hidden = false;
    });
  }
}

const keyOf = ({ seq, index }: BlockRef) => `${seq}/${index}`;

function messageText(params: unknown): string {
  const content = (params as { content?: unknown } | undefined)?.content;
  if (!Array.isArray(content)) return "";
  return content
    .flatMap((item) => (item?.type === "text" && typeof item.text === "string" ? [item.text] : []))
    .join("\n")
    .trim()
    .slice(0, 10_000);
}
