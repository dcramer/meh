import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { after, afterEach } from "node:test";
import { VIEW } from "../../build.mjs";
import { serve } from "../../dev/server.ts";
import type { FrameHears, ViewHears, ViewSays } from "../../src/proto.ts";
import { documents, looks } from "../from-rust.ts";
import { type Tab, launch } from "./chrome.ts";
import { NOW } from "./host.ts";

const TOKEN = "the-token";
const [BEFORE, GUARD] = (await readFile(VIEW, "utf8")).split(/<script>|<\/script>/) as [string, string];
const hash = (text: string) => `sha256-${createHash("sha256").update(text).digest("base64")}`;
const cantEndItsScript = (code: string) => code.replace(/<(?=\/script|script|!--)/gi, "\\x3c");
const inAnAttribute = (text: string) => text.replaceAll("&", "&amp;").replaceAll('"', "&quot;").replaceAll("<", "&lt;");

type Theme = "dark" | "light";
type Given = { code: string; html?: string; kept?: unknown; theme?: Theme; at?: unknown; data?: unknown; threads?: unknown };

function documentOf({ code, html = "", kept, theme = "dark" }: Given) {
  const its = documents.get(theme)!;
  const safe = cantEndItsScript(code);
  const meta = '<meta name="meh-kept" content="&quot;%KEPT%&quot;">';
  const fill = (text: string, parts: [string, string][]) => parts.reduce((all, [name, with_]) => all.replace(name, () => with_), text);
  return {
    policy: fill(its.policy, [[hash("%GUARD%"), hash(GUARD)], [hash("%CODE%"), hash(safe)]]),
    html: fill(its.html, [[meta, kept === undefined ? "" : meta.replace("&quot;%KEPT%&quot;", () => inAnAttribute(JSON.stringify(kept)))], ["%BEFORE%", BEFORE], ["%GUARD%", GUARD], ["%CODE%", safe], ["%HTML%", html]]),
  };
}

const IS_ITS_APP = `
  Date.now = () => ${NOW};
  if (window === top) {
    window.posted = [];
    window.notes = [];
    window.ipc = { postMessage: (said) => window.posted.push(JSON.parse(said)) };
    addEventListener("message", ({ data }) => data?.note && window.notes.push(data.note));
  }
`;

export class Page {
  readonly tab: Tab;
  readonly leaks: string[];
  readonly #server: Awaited<ReturnType<typeof serve>>;
  #number = 0;
  #read = 0;

  constructor(tab: Tab, server: Awaited<ReturnType<typeof serve>>) {
    this.tab = tab;
    this.leaks = server.leaks;
    this.#server = server;
  }

  tell(hears: FrameHears) {
    return this.tab.run(`meh.hear(${JSON.stringify(hears)})`);
  }

  passes(hears: ViewHears) {
    return this.tell({ tell: "passes", number: this.#number, said: JSON.stringify(hears) });
  }

  async shows(given: Given) {
    const number = ++this.#number;
    const path = `/view/${crypto.randomUUID()}`;
    this.#server.documents.set(path, documentOf(given));
    this.#read = await this.tab.run("return posted.length");
    await this.tell({ tell: "shows", number, at: new URL(path, this.#server.frames).href, title: "A page" });
    await this.tab.until(`return posted.some((it) => it.call === "began" && it.number === ${number})`);
    await this.passes(looks[given.theme === "light" ? 1 : 0]!);
    const { at, data = null, threads } = given;
    await this.passes({ tell: "draws", data, ...(at === undefined ? {} : { at }), ...(threads === undefined ? {} : { threads }) });
  }

  async all(): Promise<ViewSays[]> {
    const posted: { call: string; said: string }[] = await this.tab.run(`return posted.slice(${this.#read}).filter((it) => it.call === "said" && it.number === ${this.#number} && it.token === ${JSON.stringify(TOKEN)})`);
    return posted.map(({ said }) => JSON.parse(said));
  }

  async calls(): Promise<ViewSays[]> {
    return (await this.all()).filter(({ call }) => call === "open" || call === "act" || call === "details");
  }

  notes(): Promise<string[]> {
    return this.tab.run("return notes");
  }

  async untilNoted(note: string): Promise<string[]> {
    await this.tab.until(`return notes.includes(${JSON.stringify(note)})`);
    return this.notes();
  }
}

export function viewsForTests(): { open(given: Given, options?: { width?: number; height?: number; isTouched?: boolean }): Promise<Page> } {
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
    async open(given, { width = 800, height = 600, isTouched = false } = {}) {
      const { server, chrome } = await (started ??= start());
      const tab = await chrome.tab();
      if (isTouched) await tab.isTouched();
      await tab.size(width, height);
      await tab.inject(IS_ITS_APP);
      await tab.send("Page.navigate", { url: `${server.url}frame.html#the-key` });
      await tab.until("return window.posted?.some((it) => it.call === 'ready' && it.key === 'the-key')");
      const page = new Page(tab, server);
      await page.tell({ tell: "start", token: TOKEN });
      await page.tell({ tell: "looks", theme: given.theme ?? "dark", ground: "#191a1d" });
      await page.shows(given);
      return page;
    },
  };
}
