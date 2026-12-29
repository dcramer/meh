import { el, iconButton } from "../dom.ts";
import type { Send } from "../markdown-view.ts";
import type { ReplyPart } from "../proto.ts";
import { type SourceRef, clampChars, replySnippet, sourceReplyTo } from "./targets.ts";

const PICK_TIMEOUT_MS = 400;
const MAX_LABEL = 160;
const MAX_TAG = 40;
const MAX_EXCERPT = 400;
const MAX_SNAPSHOT_B64 = 450_000;

export const PICK_METHOD = "meh/reply-pick";
export const HOVER_METHOD = "meh/reply-hover";

export interface FramePickHost {
  readonly el: HTMLElement;
  readonly stage: HTMLElement;
  readonly send: Send;
  readonly source: SourceRef | null;
  frameElement(): HTMLIFrameElement | null;
  postToFrame(message: object): void;
}

type Pending = {
  id: string;
  timer: ReturnType<typeof setTimeout>;
  resolve: (result: unknown) => void;
};

type Rect = { left: number; top: number; width: number; height: number };

export class FrameAnnotator {
  readonly button: HTMLButtonElement;
  #host: FramePickHost;
  #mode: "html" | "model";
  #on = false;
  #seq = 0;
  #gen = 0;
  #pendingPick: Pending | null = null;
  #pendingHover: Pending | null = null;
  #hoverRaf = 0;
  #lastHover: { x: number; y: number } | null = null;
  #overlay = el("div", { class: "annotate-overlay frame-overlay", hidden: true });
  #hoverBox = el("div", { class: "annotate-hover", hidden: true });

  constructor(host: FramePickHost, mode: "html" | "model") {
    this.#host = host;
    this.#mode = mode;
    this.button = iconButton("annotate", "Annotate", () => this.toggle());
    this.button.classList.add("frame-annotate");
    this.button.setAttribute("aria-pressed", "false");
    this.#overlay.append(this.#hoverBox);
    this.#host.stage.append(this.#overlay);
    this.#host.el.append(this.button);

    this.#overlay.addEventListener("pointermove", (event) => this.#onHover(event));
    this.#overlay.addEventListener("pointerleave", () => this.#hideHover());
    this.#overlay.addEventListener("click", (event) => {
      event.preventDefault();
      event.stopPropagation();
      void this.#pickAt(event.clientX, event.clientY);
    });
    this.#overlay.addEventListener("contextmenu", (event) => {
      event.preventDefault();
      event.stopPropagation();
      void this.#pickAt(event.clientX, event.clientY);
    });
    this.#host.el.addEventListener("keydown", (event) => {
      if (event.key === "Escape" && this.#on) {
        event.preventDefault();
        event.stopPropagation();
        this.toggle(false);
      }
    });
  }

  get active(): boolean {
    return this.#on;
  }

  toggle(next = !this.#on) {
    if (this.#on === next) return;
    if (next && !this.#host.frameElement()) return;
    this.#on = next;
    this.button.setAttribute("aria-pressed", String(next));
    this.#overlay.hidden = !next;
    this.#hideHover();
    if (next) {
      if (this.#overlay.parentElement !== this.#host.stage) this.#host.stage.append(this.#overlay);
    } else {
      this.#gen++;
      this.#clearPending();
    }
  }

  reset() {
    this.#gen++;
    this.#clearPending();
    this.#hideHover();
    if (this.#on) {
      this.#on = false;
      this.button.setAttribute("aria-pressed", "false");
      this.#overlay.hidden = true;
    }
  }

  acceptResponse(data: unknown): boolean {
    if (typeof data !== "object" || data === null) return false;
    const { id, method, result } = data as { id?: unknown; method?: unknown; result?: unknown };
    if (method !== undefined || typeof id !== "string") return false;
    if (this.#pendingPick && this.#pendingPick.id === id) {
      const pending = this.#pendingPick;
      this.#pendingPick = null;
      clearTimeout(pending.timer);
      pending.resolve(result);
      return true;
    }
    if (this.#pendingHover && this.#pendingHover.id === id) {
      const pending = this.#pendingHover;
      this.#pendingHover = null;
      clearTimeout(pending.timer);
      pending.resolve(result);
      return true;
    }
    return false;
  }

  #clearPending() {
    if (this.#hoverRaf) {
      cancelAnimationFrame(this.#hoverRaf);
      this.#hoverRaf = 0;
    }
    if (this.#pendingPick) {
      clearTimeout(this.#pendingPick.timer);
      const pending = this.#pendingPick;
      this.#pendingPick = null;
      pending.resolve(null);
    }
    if (this.#pendingHover) {
      clearTimeout(this.#pendingHover.timer);
      const pending = this.#pendingHover;
      this.#pendingHover = null;
      pending.resolve(null);
    }
  }

  #hideHover() {
    this.#hoverBox.hidden = true;
  }

  #frameCoords(clientX: number, clientY: number): { x: number; y: number; rect: DOMRect } | null {
    const frame = this.#host.frameElement();
    if (!frame) return null;
    const rect = frame.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;
    return {
      x: Math.max(0, Math.min(rect.width, clientX - rect.left)),
      y: Math.max(0, Math.min(rect.height, clientY - rect.top)),
      rect,
    };
  }

  #askFrame(kind: "pick" | "hover", method: string, x: number, y: number): Promise<unknown> {
    const existing = kind === "pick" ? this.#pendingPick : this.#pendingHover;
    if (existing) {
      clearTimeout(existing.timer);
      if (kind === "pick") this.#pendingPick = null;
      else this.#pendingHover = null;
      existing.resolve(null);
    }
    const id = `meh-${kind}-${++this.#seq}-${Math.random().toString(36).slice(2, 10)}`;
    return new Promise((resolve) => {
      const timer = setTimeout(() => {
        if (kind === "pick" && this.#pendingPick?.id === id) this.#pendingPick = null;
        if (kind === "hover" && this.#pendingHover?.id === id) this.#pendingHover = null;
        resolve(null);
      }, PICK_TIMEOUT_MS);
      const pending: Pending = { id, timer, resolve };
      if (kind === "pick") this.#pendingPick = pending;
      else this.#pendingHover = pending;
      this.#host.postToFrame({ id, method, params: { x, y } });
    });
  }

  #onHover(event: PointerEvent) {
    if (!this.#on) return;
    this.#lastHover = { x: event.clientX, y: event.clientY };
    if (this.#hoverRaf) return;
    this.#hoverRaf = requestAnimationFrame(() => {
      this.#hoverRaf = 0;
      if (!this.#on || !this.#lastHover) return;
      const point = this.#frameCoords(this.#lastHover.x, this.#lastHover.y);
      if (!point) return this.#hideHover();
      void this.#askFrame("hover", HOVER_METHOD, point.x, point.y).then((result) => {
        if (!this.#on) return;
        const box = sanitizeRect(result, point.rect);
        if (!box) return this.#hideHover();
        const overlayRect = this.#overlay.getBoundingClientRect();
        this.#hoverBox.style.left = `${point.rect.left - overlayRect.left + box.left}px`;
        this.#hoverBox.style.top = `${point.rect.top - overlayRect.top + box.top}px`;
        this.#hoverBox.style.width = `${box.width}px`;
        this.#hoverBox.style.height = `${box.height}px`;
        this.#hoverBox.hidden = false;
      });
    });
  }

  async #pickAt(clientX: number, clientY: number) {
    const source = this.#host.source;
    const point = this.#frameCoords(clientX, clientY);
    if (!source || !point) {
      this.toggle(false);
      return;
    }
    const gen = this.#gen;
    const raw = await this.#askFrame("pick", PICK_METHOD, point.x, point.y);
    if (gen !== this.#gen) return;
    this.toggle(false);
    if (this.#mode === "html") {
      const parsed = sanitizeHtmlPick(raw);
      const replyTo = parsed
        ? sourceReplyTo(source, parsed.part, parsed.excerpt)
        : sourceReplyTo(source);
      this.#host.send({ call: "replyTo", replyTo });
      return;
    }
    const parsed = sanitizeModelPick(raw);
    const snapshot = parsed?.snapshot;
    const replyTo = {
      ...sourceReplyTo(source, parsed?.part),
      ...(snapshot && { has_snapshot: true }),
    };
    this.#host.send({ call: "replyTo", replyTo, ...(snapshot && { snapshot }) });
  }
}

function sanitizeRect(result: unknown, frameRect: DOMRect): Rect | null {
  if (typeof result !== "object" || result === null) return null;
  const raw = (result as { rect?: unknown }).rect;
  if (typeof raw !== "object" || raw === null) return null;
  const { left, top, width, height } = raw as Record<string, unknown>;
  if (
    typeof left !== "number" ||
    typeof top !== "number" ||
    typeof width !== "number" ||
    typeof height !== "number" ||
    !Number.isFinite(left) ||
    !Number.isFinite(top) ||
    !Number.isFinite(width) ||
    !Number.isFinite(height)
  ) {
    return null;
  }
  const l = Math.max(0, Math.min(frameRect.width, left));
  const t = Math.max(0, Math.min(frameRect.height, top));
  const r = Math.max(l, Math.min(frameRect.width, left + width));
  const b = Math.max(t, Math.min(frameRect.height, top + height));
  if (r - l < 2 || b - t < 2) return null;
  return { left: l, top: t, width: r - l, height: b - t };
}

function sanitizeHtmlPick(result: unknown): { part: ReplyPart; excerpt: string } | null {
  if (typeof result !== "object" || result === null) return null;
  const record = result as Record<string, unknown>;
  const rawLabel = typeof record.label === "string" ? clampChars(replySnippet(record.label), MAX_LABEL) : "";
  const rawTag =
    typeof record.tag === "string"
      ? record.tag.toLowerCase().replace(/[^a-z0-9:-]/g, "").slice(0, MAX_TAG)
      : "";
  const excerpt = typeof record.excerpt === "string" ? clampChars(record.excerpt, MAX_EXCERPT) : "";
  if (!rawLabel && !rawTag && !excerpt) return null;
  return {
    part: {
      is: "element",
      label: rawLabel || (rawTag ? `<${rawTag}>` : "element"),
      ...(rawTag && { tag: rawTag }),
    },
    excerpt,
  };
}

function sanitizeModelPick(result: unknown): { part?: ReplyPart; snapshot?: string } | null {
  if (typeof result !== "object" || result === null) return null;
  const record = result as Record<string, unknown>;
  const name = typeof record.name === "string" ? clampChars(replySnippet(record.name), MAX_LABEL) : "";
  const node =
    typeof record.node === "number" && Number.isInteger(record.node) && record.node >= 0 && record.node <= 1_000_000
      ? record.node
      : undefined;
  let point: [number, number, number] | undefined;
  if (
    Array.isArray(record.point) &&
    record.point.length === 3 &&
    record.point.every((v) => typeof v === "number" && Number.isFinite(v))
  ) {
    const clampAxis = (v: number) => Math.max(-1_000_000, Math.min(1_000_000, Math.round(v)));
    point = [clampAxis(record.point[0]), clampAxis(record.point[1]), clampAxis(record.point[2])];
  }
  const snapshot =
    typeof record.snapshot === "string" &&
    record.snapshot.length > 0 &&
    record.snapshot.length <= MAX_SNAPSHOT_B64 &&
    /^[A-Za-z0-9+/=]+$/.test(record.snapshot)
      ? record.snapshot
      : undefined;
  const part: ReplyPart | undefined =
    name || node !== undefined || point
      ? {
          is: "mesh",
          ...(name && { name }),
          ...(node !== undefined && { node }),
          ...(point && { point }),
        }
      : undefined;
  if (!part && !snapshot) return null;
  return { ...(part && { part }), ...(snapshot && { snapshot }) };
}
