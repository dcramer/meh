import type { Given } from "../cards/iframe-registry.ts";
import { el } from "../dom.ts";
import type { FrameOf, Look } from "../proto.ts";
import { type MermaidSurface, themeSignatureOf } from "./signature.ts";

const MAX_CACHE_ENTRIES = 64;
const MAX_CACHE_BYTES = 2 * 1024 * 1024;
const MAX_SOURCE_BYTES = 50 * 1024;
const READY_TIMEOUT_MS = 15_000;
const RENDER_TIMEOUT_MS = 15_000;

export type MermaidErrorKind = "syntax" | "timeout" | "too_large" | "unavailable" | "render";

export type MermaidRenderResult =
  | { svg: string; width: number; height: number }
  | { errorKind: MermaidErrorKind; error: string };

export interface MermaidHost {
  readonly look: Look;
  frame(of: FrameOf): Given;
}

type CacheEntry = {
  result: MermaidRenderResult;
  bytes: number;
};

type QueuedRender = {
  source: string;
  look: Look;
  surface: MermaidSurface;
  key: string;
  resolve: (result: MermaidRenderResult) => void;
};

type ActiveRender = {
  id: number;
  timer: ReturnType<typeof setTimeout>;
  finish: (result: MermaidRenderResult) => void;
};

type IncomingMessage =
  | { type: "mermaid-ready" }
  | { type: "mermaid-result"; id: number; svg?: string; width?: number; height?: number; errorKind?: string; error?: string };

const encoder = new TextEncoder();

export function svgToDataUrl(svg: string): string {
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

function entryBytes(key: string, result: MermaidRenderResult): number {
  return key.length + ("svg" in result ? result.svg.length : result.error.length);
}

function isCacheable(result: MermaidRenderResult): boolean {
  return "svg" in result || result.errorKind === "syntax";
}

function parseErrorKind(kind: unknown): MermaidErrorKind {
  return kind === "syntax" ? "syntax" : "render";
}

export class MermaidRenderer {
  #host: MermaidHost;
  #cache = new Map<string, CacheEntry>();
  #cacheBytes = 0;
  #watchers = new Map<Element, () => void>();
  #queue: QueuedRender[] = [];
  #frame: HTMLIFrameElement | null = null;
  #leave: (() => void) | null = null;
  #ready: Promise<HTMLIFrameElement | null> | null = null;
  #onReady: ((frame: HTMLIFrameElement | null) => void) | null = null;
  #readyTimer: ReturnType<typeof setTimeout> | undefined;
  #active: ActiveRender | null = null;
  #busy = false;
  #nextId = 0;

  constructor(host: MermaidHost) {
    this.#host = host;
    window.addEventListener("message", (event) => this.#onMessage(event));
  }

  peek(source: string, surface: MermaidSurface = "deep"): MermaidRenderResult | undefined {
    if (encoder.encode(source).length > MAX_SOURCE_BYTES) {
      return { errorKind: "too_large", error: "Diagram is too large to draw." };
    }
    const key = this.#cacheKey(source, this.#host.look, surface);
    const cached = this.#cache.get(key);
    if (!cached) return undefined;
    this.#cache.delete(key);
    this.#cache.set(key, cached);
    return cached.result;
  }

  render(source: string, surface: MermaidSurface = "deep"): Promise<MermaidRenderResult> {
    if (encoder.encode(source).length > MAX_SOURCE_BYTES) {
      return Promise.resolve({ errorKind: "too_large", error: "Diagram is too large to draw." });
    }
    const look = this.#host.look;
    const key = this.#cacheKey(source, look, surface);
    const cached = this.#cache.get(key);
    if (cached) {
      this.#cache.delete(key);
      this.#cache.set(key, cached);
      return Promise.resolve(cached.result);
    }
    return new Promise((resolve) => {
      this.#queue.push({ source, look, surface, key, resolve });
      void this.#drain();
    });
  }

  watch(node: Element, listener: () => void) {
    this.#watchers.set(node, listener);
  }

  release(from: Element) {
    for (const node of [...this.#watchers.keys()]) {
      if (from.contains(node)) this.#watchers.delete(node);
    }
  }

  changed() {
    for (const [node, listener] of [...this.#watchers]) {
      if (!node.isConnected) {
        this.#watchers.delete(node);
        continue;
      }
      listener();
    }
  }

  resetPending() {
    this.#watchers.clear();
    const pending = this.#queue.splice(0);
    for (const job of pending) job.resolve({ errorKind: "unavailable", error: "Couldn't draw diagram." });
    if (this.#ready && (!this.#frame || this.#onReady)) this.#teardown();
  }

  clear() {
    this.#watchers.clear();
    const pending = this.#queue.splice(0);
    for (const job of pending) job.resolve({ errorKind: "unavailable", error: "Couldn't draw diagram." });
    this.#teardown();
  }

  #cacheKey(source: string, look: Look, surface: MermaidSurface): string {
    return `${themeSignatureOf(look, surface)}\0${source}`;
  }

  #store(key: string, result: MermaidRenderResult) {
    if (!isCacheable(result)) return;
    const bytes = entryBytes(key, result);
    if (bytes > MAX_CACHE_BYTES) return;
    const existing = this.#cache.get(key);
    if (existing) {
      this.#cacheBytes -= existing.bytes;
      this.#cache.delete(key);
    }
    while (this.#cache.size >= MAX_CACHE_ENTRIES || this.#cacheBytes + bytes > MAX_CACHE_BYTES) {
      const oldestKey = this.#cache.keys().next().value;
      if (oldestKey === undefined) break;
      const oldest = this.#cache.get(oldestKey)!;
      this.#cacheBytes -= oldest.bytes;
      this.#cache.delete(oldestKey);
    }
    this.#cache.set(key, { result, bytes });
    this.#cacheBytes += bytes;
  }

  async #drain() {
    if (this.#busy) return;
    this.#busy = true;
    try {
      while (this.#queue.length > 0) {
        const job = this.#queue.shift()!;
        const cached = this.#cache.get(job.key);
        if (cached) {
          job.resolve(cached.result);
          continue;
        }
        const frame = await this.#ensureFrame();
        if (!frame?.contentWindow) {
          job.resolve({ errorKind: "unavailable", error: "Couldn't draw diagram." });
          continue;
        }
        const result = await this.#runInFrame(frame, job.source, job.look, job.surface);
        this.#store(job.key, result);
        job.resolve(result);
      }
    } finally {
      this.#busy = false;
      if (this.#queue.length > 0) void this.#drain();
    }
  }

  #ensureFrame(): Promise<HTMLIFrameElement | null> {
    if (this.#frame && !this.#frame.isConnected && !this.#onReady) {
      this.#teardown();
    }
    if (this.#frame && this.#frame.isConnected && !this.#onReady) {
      return Promise.resolve(this.#frame);
    }
    if (this.#ready) return this.#ready;
    const ready = (async (): Promise<HTMLIFrameElement | null> => {
      const { address, leave } = this.#host.frame({ is: "mermaid" });
      this.#leave = leave;
      const at = await address;
      if (this.#leave !== leave) return null;
      if (!at) {
        this.#teardown();
        return null;
      }
      const frame = el("iframe", { class: "mermaid-worker", title: "Mermaid renderer" });
      frame.setAttribute("sandbox", "allow-scripts");
      frame.setAttribute("aria-hidden", "true");
      frame.referrerPolicy = "no-referrer";
      frame.tabIndex = -1;
      this.#frame = frame;
      const loaded = new Promise<HTMLIFrameElement | null>((resolve) => {
        this.#onReady = resolve;
        this.#readyTimer = setTimeout(() => {
          if (this.#onReady === resolve) this.#teardown();
        }, READY_TIMEOUT_MS);
      });
      frame.src = at;
      document.body.append(frame);
      return loaded;
    })();
    this.#ready = ready;
    return ready;
  }

  #runInFrame(frame: HTMLIFrameElement, source: string, look: Look, surface: MermaidSurface): Promise<MermaidRenderResult> {
    return new Promise((resolve) => {
      const id = ++this.#nextId;
      const finish = (result: MermaidRenderResult) => {
        if (this.#active?.id !== id) return;
        clearTimeout(this.#active.timer);
        this.#active = null;
        resolve(result);
      };
      const timer = setTimeout(() => {
        if (this.#active?.id !== id) return;
        finish({ errorKind: "timeout", error: "Took too long to draw." });
        this.#teardown();
      }, RENDER_TIMEOUT_MS);
      this.#active = { id, timer, finish };
      try {
        frame.contentWindow!.postMessage({ type: "mermaid-render", id, source, look, surface }, "*");
      } catch {
        this.#teardown();
      }
    });
  }

  #onMessage(event: MessageEvent) {
    if (!this.#frame || event.source !== this.#frame.contentWindow) return;
    const data = event.data as Partial<IncomingMessage> | null;
    if (!data || typeof data !== "object") return;
    if (data.type === "mermaid-ready") {
      clearTimeout(this.#readyTimer);
      this.#readyTimer = undefined;
      const resolve = this.#onReady;
      this.#onReady = null;
      resolve?.(this.#frame);
      return;
    }
    if (data.type === "mermaid-result" && typeof data.id === "number" && this.#active?.id === data.id) {
      if (
        typeof data.svg === "string" &&
        data.svg.trimStart().startsWith("<svg") &&
        typeof data.width === "number" &&
        Number.isFinite(data.width) &&
        data.width > 0 &&
        typeof data.height === "number" &&
        Number.isFinite(data.height) &&
        data.height > 0
      ) {
        this.#active.finish({ svg: data.svg, width: data.width, height: data.height });
      } else {
        this.#active.finish({
          errorKind: parseErrorKind(data.errorKind),
          error: typeof data.error === "string" && data.error.trim() ? data.error : "Couldn't draw diagram.",
        });
      }
    }
  }

  #teardown() {
    clearTimeout(this.#readyTimer);
    this.#readyTimer = undefined;
    const onReady = this.#onReady;
    this.#onReady = null;
    onReady?.(null);
    this.#active?.finish({ errorKind: "unavailable", error: "Couldn't draw diagram." });
    this.#frame?.remove();
    this.#frame = null;
    this.#ready = null;
    this.#leave?.();
    this.#leave = null;
  }
}
