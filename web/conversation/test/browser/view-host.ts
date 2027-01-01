import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { after, afterEach } from "node:test";
import { VIEW } from "../../build.mjs";
import { serve } from "../../dev/server.ts";
import type { FrameCommand, PageEvent, PageRequest } from "../../src/proto.ts";
import { documents, themes } from "../from-rust.ts";
import { type Tab, launch } from "./chrome.ts";
import { NOW } from "./host.ts";

const TOKEN = "the-token";
const [HEAD, BRIDGE] = (await readFile(VIEW, "utf8")).split(/<script>|<\/script>/) as [string, string];
const hash = (text: string) => `sha256-${createHash("sha256").update(text).digest("base64")}`;
const scriptText = (code: string) => code.replace(/<(?=\/script|script|!--)/gi, "\\x3c");
const attributeText = (text: string) => text.replaceAll("&", "&amp;").replaceAll('"', "&quot;").replaceAll("<", "&lt;");

type Theme = "dark" | "light";
type Platform = "desktop" | "mobile";
type PageOptions = { code: string; html?: string; state?: unknown; theme?: Theme; platform?: Platform; at?: unknown; data?: unknown; threads?: unknown };

function documentOf({ code, html = "", state, theme = "dark", platform = "desktop" }: PageOptions) {
  const its = documents.get(theme)!;
  const safe = scriptText(code);
  const meta = '<meta name="meh-state" content="&quot;%STATE%&quot;">';
  const fill = (text: string, parts: [string, string][]) => parts.reduce((all, [name, with_]) => all.replace(name, () => with_), text);
  return {
    policy: fill(its.policy, [[hash("%BRIDGE%"), hash(BRIDGE)], [hash("%CODE%"), hash(safe)]]),
    html: fill(its.html, [
      ['data-platform="desktop"', `data-platform="${platform}"`],
      [meta, state === undefined ? "" : meta.replace("&quot;%STATE%&quot;", () => attributeText(JSON.stringify(state)))],
      ["%HEAD%", HEAD],
      ["%BRIDGE%", BRIDGE],
      ["%CODE%", safe],
      ["%HTML%", html],
    ]),
  };
}

const APP_SCRIPT = `
  Date.now = () => ${NOW};
  if (window === top) {
    window.posted = [];
    window.notes = [];
    window.ipc = { postMessage: (message) => window.posted.push(JSON.parse(message)) };
    addEventListener("message", ({ data }) => data?.note && window.notes.push(data.note));
  }
`;

export class Page {
  readonly tab: Tab;
  readonly leaks: string[];
  readonly #server: Awaited<ReturnType<typeof serve>>;
  #document = 0;
  #read = 0;

  constructor(tab: Tab, server: Awaited<ReturnType<typeof serve>>) {
    this.tab = tab;
    this.leaks = server.leaks;
    this.#server = server;
  }

  command(command: FrameCommand) {
    return this.tab.run(`meh.receive(${JSON.stringify(command)})`);
  }

  send(event: PageEvent) {
    return this.command({ type: "post", document: this.#document, message: JSON.stringify(event) });
  }

  async load(options: PageOptions) {
    const document = ++this.#document;
    const path = `/view/${crypto.randomUUID()}`;
    this.#server.documents.set(path, documentOf(options));
    this.#read = await this.tab.run("return posted.length");
    await this.command({ type: "load", document, url: new URL(path, this.#server.frames).href, title: "A page", swap: false });
    await this.tab.until(`return posted.some((it) => it.type === "loaded" && it.document === ${document})`);
    await this.tab.untilInFrameOrGone("return innerWidth > 0");
    await this.send(themes[options.theme === "light" ? 1 : 0]!);
    const { at, data = null, threads } = options;
    await this.send({ type: "render", data, ...(at === undefined ? {} : { at }), ...(threads === undefined ? {} : { threads }) });
  }

  async reload() {
    await this.tab.reload();
    await this.tab.until("return window.posted?.some((it) => it.type === 'ready' && it.key === 'the-key')");
    await this.command({ type: "start", token: TOKEN });
  }

  messages(): Promise<{ message: string; user_activation: boolean }[]> {
    return this.tab.run(`return posted.slice(${this.#read}).filter((it) => it.type === "message" && it.document === ${this.#document} && it.token === ${JSON.stringify(TOKEN)})`);
  }

  async requests(): Promise<PageRequest[]> {
    return (await this.messages()).map(({ message }) => JSON.parse(message));
  }

  async pageRequests(): Promise<PageRequest[]> {
    return (await this.requests()).filter((it) => "id" in it);
  }

  notes(): Promise<string[]> {
    return this.tab.run("return notes");
  }

  async untilNoted(note: string): Promise<string[]> {
    await this.tab.until(`return notes.includes(${JSON.stringify(note)})`);
    return this.notes();
  }
}

export function pagesForTests(): { open(options: PageOptions, size?: { width?: number; height?: number; isTouched?: boolean }): Promise<Page> } {
  const start = async () => {
    const server = await serve();
    const chrome = await launch().catch((error) => {
      server.close();
      throw error;
    });
    return { server, chrome };
  };
  let started: ReturnType<typeof start> | undefined;
  afterEach(async () => (await started)?.chrome.closeTabs());
  after(async () => {
    const its = await started;
    its?.server.close();
    await its?.chrome.close();
  });
  return {
    async open(options, { width = 800, height = 600, isTouched = false } = {}) {
      const { server, chrome } = await (started ??= start());
      const tab = await chrome.tab();
      if (isTouched) await tab.isTouched();
      await tab.size(width, height);
      await tab.inject(APP_SCRIPT);
      await tab.send("Page.navigate", { url: `${server.url}frame.html#the-key` });
      await tab.until("return window.posted?.some((it) => it.type === 'ready' && it.key === 'the-key')");
      const page = new Page(tab, server);
      await page.command({ type: "start", token: TOKEN });
      await page.command({ type: "set_theme", theme: options.theme ?? "dark", background: "#141517" });
      await page.load(options);
      return page;
    },
  };
}
