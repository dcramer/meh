import { type File, read } from "../media-loader.ts";
import { asDataUrl } from "../image-loader.ts";
import { el } from "../dom.ts";
import { target } from "../markdown.ts";
import type { Block, Data, FrameOf, MediaIs } from "../proto.ts";
import { FrameAnnotator } from "../replies/frame-pick.ts";
import { sourceFromIts } from "../replies/targets.ts";
import type { Component, Its } from "./component.ts";
import { type Need, type Preview, TALLEST_IN_THREAD, Framed, fileOf, previewIn } from "./iframe-card.ts";
import { type AppMethod, keyOf } from "./iframe-registry.ts";
import { isWords } from "./mime.ts";
import { CARD, DRAWN, PROTOCOL } from "./protocol.ts";

const HEIGHT = { least: 40, first: 240, most: 640 };
const READ_FIRST_MS = 500;
const MOST_CALLS = 8;
const MOST_BYTES = 1024 * 1024;
const NOT_SUPPORTED = -32601;

type Message = { id?: unknown; method?: unknown; params?: unknown };
type Reply = { result: unknown; moves?: Transferable[] } | { error: string; code?: number };

type Shown = { uri: string; mime: string; data: Data; at: File | null };

export interface Speaks {
  title: string;
  page: FrameOf;
  isOurs: boolean;
  needs: Need[];
  file: Shown | null;
  given: { input: unknown; result: unknown };
}

export class AppFrame extends Framed {
  protected title: string;
  protected readonly what: MediaIs;
  protected readonly page: FrameOf;
  #speaks: Speaks;
  #preview: Preview | null;
  #ask = el("div", { class: "ask-app", hidden: true });
  #calls = 0;
  #isReady = false;
  #knowsCards = false;
  #annotator: FrameAnnotator | null = null;

  constructor(its: Its, speaks: Speaks, preview: Preview | null = null) {
    super(its, { isViewed: speaks.isOurs || !!preview, preview });
    this.title = speaks.title;
    this.what = speaks.isOurs ? "light" : "original";
    this.page = speaks.page;
    this.#speaks = speaks;
    this.#preview = preview;
    this.el.append(this.#ask);
    if (speaks.page.is === "model") {
      this.#annotator = new FrameAnnotator(
        {
          el: this.el,
          stage: this.stage,
          send: its.send,
          source: sourceFromIts(its),
          frameElement: () => this.frame,
          postToFrame: (message) => this.post(message),
        },
        "model",
      );
    }
  }

  get #around() {
    return this.its.frames.around;
  }

  protected needs(): Need[] {
    const { needs, file } = this.#speaks;
    return file?.at ? [...needs, { file: file.at }] : needs;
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

  protected override fails(...how: Parameters<Framed["fails"]>) {
    this.#isReady = false;
    this.#knowsCards = false;
    this.#annotator?.reset();
    this.#settle?.(false);
    super.fails(...how);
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

  protected receive(data: unknown) {
    if (typeof data !== "object" || data === null) return;
    if (this.#annotator?.acceptResponse(data)) return;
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
    if (method === DRAWN && this.#knowsCards) this.drawn();
    if (method === "ui/notifications/initialized" && !this.#isReady) {
      this.#isReady = true;
      const { input, result } = this.#speaks.given;
      this.post({ method: "ui/notifications/tool-input", params: { arguments: input ?? {} } });
      this.post({ method: "ui/notifications/tool-result", params: result ?? { content: [] } });
      if (!this.#knowsCards) this.drawn();
    }
  }

  async #request(method: string, params: unknown): Promise<Reply> {
    const failed = { result: { isError: true } };
    const { file } = this.#speaks;
    if (file && method === "resources/read" && file.uri === (params as { uri?: unknown } | undefined)?.uri) return this.#counted(() => this.#read(file));
    if (this.#speaks.isOurs && method !== "ui/initialize" && method !== "ping") return notSupported(method);
    switch (method) {
      case "ui/initialize":
        this.hasAnswered = true;
        this.#knowsCards = saysItKnowsCards(params);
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

  async #read({ uri, mime, data, at }: Shown): Promise<Reply> {
    const body = at && (await read(at.at));
    if (at && !body) {
      if (this.isAwaited) this.fails();
      return { error: "That file isn't here." };
    }
    const answers = (its: { text: string } | { blob: string | ArrayBuffer }, moves: Transferable[] = []): Reply => ({
      result: { contents: [{ uri, mimeType: mime, ...its }] },
      moves,
    });
    if (isWords(data)) return answers({ text: body ? await body.text() : "text" in data ? data.text : "" });
    const inline = "base64" in data ? data.base64 : "";
    if (!this.#knowsCards) return answers({ blob: body ? ((await asDataUrl(body)) ?? "").replace(/^[^,]*,/, "") : inline });
    const blob = body ? await body.arrayBuffer() : Uint8Array.from(atob(inline), (char) => char.charCodeAt(0)).buffer;
    return answers({ blob }, [blob]);
  }

  async #counted(does: () => Promise<Reply>): Promise<Reply> {
    if (this.#calls >= MOST_CALLS) return { error: "Too many calls at once." };
    this.#calls++;
    try {
      return await does();
    } finally {
      this.#calls--;
    }
  }

  async #forward(method: AppMethod, params: unknown): Promise<Reply> {
    let size: number;
    try {
      size = JSON.stringify(params ?? null).length;
    } catch {
      return { error: "That isn't JSON." };
    }
    if (size > MOST_BYTES) return { error: "That's too large to send." };
    return this.#counted(() => this.#around.callApp(this.its.ref, method, params ?? null));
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

function saysItKnowsCards(params: unknown): boolean {
  const { appCapabilities } = (params ?? {}) as { appCapabilities?: { experimental?: Record<string, unknown> } };
  return !!appCapabilities?.experimental?.[CARD];
}

type App = Extract<Block, { type: "app" }>;

function speaksFor(block: App, { ref }: Its): Speaks {
  const drawn = block.card?.drawn;
  const [page, given] = [fileOf(block.html), block.given ? fileOf(block.given) : null];
  const speaks: Speaks = {
    title: block.card?.name ?? `App from ${block.server}`,
    page: { is: "card", at: ref },
    isOurs: false,
    needs: [],
    file: drawn ? { uri: drawn.uri, mime: drawn.mime, data: drawn.data, at: fileOf(drawn.data, drawn.mark) } : null,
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
  has: ({ card }) => (card?.preview ? "line" : undefined),
  opensAnywhere: true,
  draws(block, its) {
    const of = previewIn(block);
    return its.frames.show(new AppFrame(its, speaksFor(block, its), of && { of, isTheFile: false, opens: "Interact", icon: "interact" }));
  },
};
