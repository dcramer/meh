import { type File, read } from "../arrival.ts";
import { el } from "../dom.ts";
import { target } from "../markdown.ts";
import type { Block } from "../proto.ts";
import type { Component, Its } from "./component.ts";
import { type Need, type Preview, TALLEST_IN_THREAD, Framed, fileOf } from "./framed.ts";
import { type AppMethod, keyOf } from "./frames.ts";
import { DRAWN, PROTOCOL } from "./says.ts";

const HEIGHT = { least: 40, first: 240, most: 640 };
const READ_FIRST_MS = 500;
const MOST_CALLS = 8;
const MOST_BYTES = 1024 * 1024;
const NOT_SUPPORTED = -32601;

type Message = { id?: unknown; method?: unknown; params?: unknown };
type Reply = { result: unknown; moves?: Transferable[] } | { error: string; code?: number };

export interface Speaks {
  title: string;
  address: string | null;
  isOurs: boolean;
  needs: Need[];
  file: { uri: string; mime: string; from: File | string } | null;
  given: { input: unknown; result: unknown };
}

export class AppFrame extends Framed {
  protected title: string;
  #speaks: Speaks;
  #preview: Preview | null;
  #ask = el("div", { class: "ask-app", hidden: true });
  #calls = 0;
  #isReady = false;

  constructor(its: Its, speaks: Speaks, preview: Preview | null = null) {
    super(its, { saysItsDrawn: speaks.isOurs, preview });
    this.title = speaks.title;
    this.#speaks = speaks;
    this.#preview = preview;
    this.el.append(this.#ask);
  }

  get #around() {
    return this.its.frames.around;
  }

  protected address(): string | null {
    return this.#speaks.address;
  }

  protected needs(): Need[] {
    const { needs, file } = this.#speaks;
    return file && typeof file.from !== "string" ? [...needs, { file: file.from }] : needs;
  }

  protected words(): string {
    const { content } = (this.#speaks.given.result ?? {}) as { content?: { type?: string; text?: string }[] };
    const text = Array.isArray(content) ? content.find((item) => item?.type === "text")?.text : undefined;
    return typeof text === "string" ? text.slice(0, 600) : "";
  }

  protected height(): number {
    if (this.#preview || this.#speaks.isOurs) return TALLEST_IN_THREAD[this.#around.host.platform];
    return this.its.frames.heights.get(keyOf(this.its.ref)) ?? HEIGHT.first;
  }

  protected saysGoodbye(): boolean {
    if (this.#isReady) this.post({ id: "teardown", method: "ui/resource-teardown", params: {} });
    return this.#isReady;
  }

  protected override fails() {
    this.#isReady = false;
    this.#settle?.(false);
    super.fails();
  }

  changed() {
    if (this.#isReady || this.#speaks.isOurs) this.post({ method: "ui/notifications/host-context-changed", params: this.#context() });
  }

  #context() {
    const { clientWidth: width, clientHeight: height } = this.stage;
    const { look, host } = this.#around;
    return {
      theme: look.isDark ? "dark" : "light",
      ...(this.#speaks.isOurs && { look }),
      displayMode: this.#mode,
      availableDisplayModes: ["inline", "fullscreen"],
      containerDimensions: this.its.isWhole ? { width, height } : { width, maxHeight: HEIGHT.most },
      platform: host.platform,
    };
  }

  get #mode() {
    return this.its.isWhole ? "fullscreen" : "inline";
  }

  receive(data: unknown) {
    if (typeof data !== "object" || data === null) return;
    const { id, method, params } = data as Message;
    if (method === undefined) {
      if (id === "teardown") this.left();
      return;
    }
    if (typeof method !== "string") return;
    if (id === undefined) return this.#notified(method, params);
    if (typeof id !== "string" && typeof id !== "number") return;
    const frame = this.frame;
    void this.#request(method, params).then((reply) => {
      if (frame !== this.frame) return;
      if ("result" in reply) this.post({ id, result: reply.result }, reply.moves);
      else this.post({ id, error: { code: reply.code ?? -32000, message: reply.error } });
    });
  }

  #sized(params: unknown) {
    const { height } = (params ?? {}) as { height?: unknown };
    const { frames, isWhole, ref } = this.its;
    if (typeof height !== "number" || !Number.isFinite(height) || isWhole || this.#settle) return;
    frames.heights.set(keyOf(ref), Math.min(Math.max(Math.ceil(height), HEIGHT.least), HEIGHT.most));
    this.fit();
  }

  #notified(method: string, params: unknown) {
    if (method === "ui/notifications/size-changed") this.#sized(params);
    if (method === DRAWN) this.drawn();
    if (method === "ui/notifications/initialized" && !this.#isReady) {
      this.#isReady = true;
      const { input, result } = this.#speaks.given;
      this.post({ method: "ui/notifications/tool-input", params: { arguments: input ?? {} } });
      this.post({ method: "ui/notifications/tool-result", params: result ?? { content: [] } });
    }
  }

  async #request(method: string, params: unknown): Promise<Reply> {
    const failed = { result: { isError: true } };
    const { file } = this.#speaks;
    if (file && method === "resources/read" && file.uri === (params as { uri?: unknown } | undefined)?.uri) return this.#read(file);
    if (this.#speaks.isOurs && method !== "ui/initialize" && method !== "ping") return notSupported(method);
    switch (method) {
      case "ui/initialize":
        this.hasAnswered = true;
        return {
          result: {
            protocolVersion: PROTOCOL,
            hostInfo: { name: "meh", version: "1" },
            hostCapabilities: this.#speaks.isOurs
              ? { serverResources: {} }
              : {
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
        if (mode === "fullscreen" && !this.its.isWhole && this.#clicked()) this.#around.openWhole(this.its.ref);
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
        return notSupported(method);
    }
  }

  async #read({ uri, mime, from }: NonNullable<Speaks["file"]>): Promise<Reply> {
    const blob = typeof from === "string" ? Uint8Array.from(atob(from), (char) => char.charCodeAt(0)).buffer : await (await read(from.at))?.arrayBuffer();
    if (!blob) {
      this.fails();
      return { error: "That file isn't here." };
    }
    return { result: { contents: [{ uri, mimeType: mime, blob }] }, moves: [blob] };
  }

  async #forward(method: AppMethod, params: unknown): Promise<Reply> {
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
      return await this.#around.callApp(this.its.ref, method, params ?? null);
    } finally {
      this.#calls--;
    }
  }

  #clicked(): boolean {
    return document.activeElement === this.frame && (navigator.userActivation?.isActive ?? false);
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

const notSupported = (method: string): Reply => ({ error: `meh doesn't support ${method.slice(0, 80)}.`, code: NOT_SUPPORTED });

function messageText(params: unknown): string {
  const content = (params as { content?: unknown } | undefined)?.content;
  if (!Array.isArray(content)) return "";
  return content
    .flatMap((item) => (item?.type === "text" && typeof item.text === "string" ? [item.text] : []))
    .join("\n")
    .trim()
    .slice(0, 10_000);
}

type App = Extract<Block, { type: "app" }>;

function speaksFor(block: App, { frames, ref }: Its): Speaks {
  const [page, given] = [fileOf(block.html), block.given ? fileOf(block.given) : null];
  const speaks: Speaks = {
    title: `App from ${block.server}`,
    address: frames.around.frameUrl(ref),
    isOurs: false,
    needs: [],
    file: null,
    given: { input: block.input, result: block.result },
  };
  const takes = async (body: Blob) => {
    const both = (await body.text().then(JSON.parse).catch(() => null)) as Speaks["given"] | null;
    if (!both) return false;
    speaks.given = both;
    speaks.needs = speaks.needs.filter(({ file }) => file !== given);
    return true;
  };
  speaks.needs = [...(given ? [{ file: given, takes }] : []), ...(page ? [{ file: page }] : [])];
  return speaks;
}

export const app: Component<App> = {
  opensAnywhere: true,
  draws: (block, its) => its.frames.show(new AppFrame(its, speaksFor(block, its))),
};
