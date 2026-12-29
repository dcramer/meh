import { el, iconButton } from "../dom.ts";
import { nameOf } from "../gallery.ts";
import type { Picture } from "../items.ts";
import type { Send } from "../markdown-view.ts";
import type { ReplyPart } from "../proto.ts";
import { registerReplyTarget, sourceFromIts, sourceReplyTo } from "./targets.ts";

const COORD_SCALE = 10_000;
const MAX_SNAPSHOT_SIDE = 960;
const MAX_BASE64_CHARS = 450_000;
const MIN_DRAG_PX = 8;

type SpotPart = Extract<ReplyPart, { is: "spot" }>;
type AreaPart = Extract<ReplyPart, { is: "area" }>;

function clampUnit(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.max(0, Math.min(1, value));
}

function toCoord(unit: number): number {
  return Math.round(clampUnit(unit) * COORD_SCALE);
}

export function normalizedSpot(img: HTMLImageElement, clientX: number, clientY: number): SpotPart | null {
  const rect = img.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return null;
  return {
    is: "spot",
    x: toCoord((clientX - rect.left) / rect.width),
    y: toCoord((clientY - rect.top) / rect.height),
  };
}

export function normalizedArea(
  img: HTMLImageElement,
  startX: number,
  startY: number,
  endX: number,
  endY: number,
): AreaPart | null {
  const rect = img.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return null;
  const x1 = clampUnit((Math.min(startX, endX) - rect.left) / rect.width);
  const y1 = clampUnit((Math.min(startY, endY) - rect.top) / rect.height);
  const x2 = clampUnit((Math.max(startX, endX) - rect.left) / rect.width);
  const y2 = clampUnit((Math.max(startY, endY) - rect.top) / rect.height);
  const width = Math.max(1, toCoord(x2 - x1));
  const height = Math.max(1, toCoord(y2 - y1));
  const x = Math.min(COORD_SCALE - width, toCoord(x1));
  const y = Math.min(COORD_SCALE - height, toCoord(y1));
  return { is: "area", x, y, width, height };
}

export function renderMarkedSnapshot(img: HTMLImageElement, part: SpotPart | AreaPart): string | null {
  if (!img.complete || img.naturalWidth <= 0 || img.naturalHeight <= 0) return null;
  const scale = Math.min(1, MAX_SNAPSHOT_SIDE / Math.max(img.naturalWidth, img.naturalHeight));
  const width = Math.max(1, Math.round(img.naturalWidth * scale));
  const height = Math.max(1, Math.round(img.naturalHeight * scale));
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  try {
    ctx.drawImage(img, 0, 0, width, height);
    const accent = getComputedStyle(document.documentElement).getPropertyValue("--news").trim() || "#e07a5f";
    if (part.is === "area") {
      const rx = (part.x / COORD_SCALE) * width;
      const ry = (part.y / COORD_SCALE) * height;
      const rw = Math.max(4, (part.width / COORD_SCALE) * width);
      const rh = Math.max(4, (part.height / COORD_SCALE) * height);
      ctx.save();
      ctx.fillStyle = "rgba(0, 0, 0, 0.36)";
      ctx.fillRect(0, 0, width, height);
      ctx.beginPath();
      ctx.rect(rx, ry, rw, rh);
      ctx.clip();
      ctx.drawImage(img, 0, 0, width, height);
      ctx.restore();
      ctx.strokeStyle = accent;
      ctx.lineWidth = Math.max(2, Math.round(Math.min(width, height) * 0.005));
      ctx.strokeRect(rx + 1, ry + 1, Math.max(2, rw - 2), Math.max(2, rh - 2));
    } else {
      const cx = (part.x / COORD_SCALE) * width;
      const cy = (part.y / COORD_SCALE) * height;
      const radius = Math.max(10, Math.round(Math.min(width, height) * 0.025));
      ctx.save();
      ctx.strokeStyle = "rgba(0, 0, 0, 0.55)";
      ctx.lineWidth = 4;
      ctx.beginPath();
      ctx.arc(cx, cy, radius, 0, Math.PI * 2);
      ctx.stroke();
      ctx.strokeStyle = accent;
      ctx.lineWidth = 2.5;
      ctx.beginPath();
      ctx.arc(cx, cy, radius, 0, Math.PI * 2);
      ctx.stroke();
      ctx.fillStyle = accent;
      ctx.beginPath();
      ctx.arc(cx, cy, 3.5, 0, Math.PI * 2);
      ctx.fill();
      ctx.restore();
    }
    const png = canvas.toDataURL("image/png");
    const pngBase64 = stripDataPrefix(png);
    if (pngBase64 && pngBase64.length <= MAX_BASE64_CHARS) return pngBase64;
    const jpeg = canvas.toDataURL("image/jpeg", 0.82);
    const jpegBase64 = stripDataPrefix(jpeg);
    return jpegBase64 && jpegBase64.length <= MAX_BASE64_CHARS ? jpegBase64 : null;
  } catch {
    return null;
  }
}

function stripDataPrefix(url: string): string | null {
  const idx = url.indexOf(";base64,");
  if (idx < 0) return null;
  const raw = url.slice(idx + ";base64,".length);
  return raw.length > 0 ? raw : null;
}

export interface AnnotateHost {
  readonly el: HTMLElement;
  readonly picture: Picture | undefined;
  currentImage(): HTMLImageElement | null;
  setAnnotating(on: boolean): void;
}

let activeImageAnnotator: ImageAnnotator | null = null;
let onAnnotateStateChange: (() => void) | null = null;

export function setImageAnnotateChangeListener(listener: () => void) {
  onAnnotateStateChange = listener;
}

export function isImageAnnotating(): boolean {
  return !!activeImageAnnotator?.active;
}

export function cancelActiveImageAnnotator(): boolean {
  return activeImageAnnotator?.cancel() ?? false;
}

export class ImageAnnotator {
  readonly button: HTMLButtonElement;
  #host: AnnotateHost;
  #send: Send;
  #on = false;
  #overlay = el("div", { class: "annotate-overlay", hidden: true });
  #box = el("div", { class: "annotate-box", hidden: true });
  #drag: { pointerId: number; startX: number; startY: number; curX: number; curY: number } | null = null;
  #onDone?: () => void;
  #onChange?: () => void;

  constructor(host: AnnotateHost, send: Send, onDone?: () => void, onChange?: () => void) {
    this.#host = host;
    this.#send = send;
    this.#onDone = onDone;
    this.#onChange = onChange;
    this.button = iconButton("annotate", "Annotate", () => this.toggle());
    this.button.setAttribute("aria-pressed", "false");
    this.#overlay.append(this.#box);
    this.#host.el.append(this.#overlay);

    this.#overlay.addEventListener("pointerdown", (event) => this.#pointerDown(event));
    this.#overlay.addEventListener("pointermove", (event) => this.#pointerMove(event));
    this.#overlay.addEventListener("pointerup", (event) => this.#pointerUp(event));
    this.#overlay.addEventListener("pointercancel", () => this.#cancelDrag());

    registerReplyTarget(this.#host.el, (_at, event) => {
      const picture = this.#host.picture;
      if (!picture) return null;
      const name = nameOf(picture);
      const source = sourceFromIts({ ref: picture.ref, name, ...(picture.path && { path: picture.path }) });
      if (!source) return null;
      const img = this.#host.currentImage();
      const spot = img && event ? normalizedSpot(img, event.clientX, event.clientY) : null;
      const snapshot = img && spot ? renderMarkedSnapshot(img, spot) : null;
      return {
        replyTo: sourceReplyTo(source, spot ?? undefined),
        ...(snapshot && { snapshot }),
        extraLines: [
          {
            icon: "copy",
            label: "Copy image",
            run: () => this.#send(picture.path ? { call: "copyFile", path: picture.path } : { call: "copyBlock", block: picture.ref }),
          },
          {
            icon: "save",
            label: "Save image",
            run: () => this.#send(picture.path ? { call: "saveFile", path: picture.path } : { call: "saveBlock", block: picture.ref }),
          },
        ],
      };
    });
  }

  get active(): boolean {
    return this.#on;
  }

  toggle(next = !this.#on) {
    if (this.#on === next) return;
    if (next && activeImageAnnotator && activeImageAnnotator !== this) {
      activeImageAnnotator.toggle(false);
    }
    this.#on = next;
    activeImageAnnotator = next ? this : activeImageAnnotator === this ? null : activeImageAnnotator;
    this.#cancelDrag();
    this.button.setAttribute("aria-pressed", String(next));
    this.#overlay.hidden = !next;
    this.#host.setAnnotating(next);
    this.#onChange?.();
    onAnnotateStateChange?.();
  }

  cancel(): boolean {
    if (!this.#on) return false;
    this.toggle(false);
    return true;
  }

  #cancelDrag() {
    this.#drag = null;
    this.#box.hidden = true;
  }

  #pointerDown(event: PointerEvent) {
    if (!this.#on || event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    this.#overlay.setPointerCapture(event.pointerId);
    this.#drag = {
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      curX: event.clientX,
      curY: event.clientY,
    };
    this.#drawBox();
  }

  #pointerMove(event: PointerEvent) {
    if (!this.#drag || event.pointerId !== this.#drag.pointerId) return;
    event.preventDefault();
    this.#drag.curX = event.clientX;
    this.#drag.curY = event.clientY;
    this.#drawBox();
  }

  #pointerUp(event: PointerEvent) {
    if (!this.#drag || event.pointerId !== this.#drag.pointerId) return;
    event.preventDefault();
    const { startX, startY } = this.#drag;
    const endX = event.clientX;
    const endY = event.clientY;
    this.#cancelDrag();
    this.#emit(startX, startY, endX, endY);
  }

  #drawBox() {
    if (!this.#drag) return;
    const stageRect = this.#overlay.getBoundingClientRect();
    const left = Math.min(this.#drag.startX, this.#drag.curX) - stageRect.left;
    const top = Math.min(this.#drag.startY, this.#drag.curY) - stageRect.top;
    const width = Math.abs(this.#drag.curX - this.#drag.startX);
    const height = Math.abs(this.#drag.curY - this.#drag.startY);
    this.#box.hidden = width < 2 && height < 2;
    this.#box.style.left = `${left}px`;
    this.#box.style.top = `${top}px`;
    this.#box.style.width = `${width}px`;
    this.#box.style.height = `${height}px`;
  }

  #emit(startX: number, startY: number, endX: number, endY: number) {
    const picture = this.#host.picture;
    const img = this.#host.currentImage();
    if (!picture || !img) {
      this.toggle(false);
      return;
    }
    const name = nameOf(picture);
    const source = sourceFromIts({ ref: picture.ref, name, ...(picture.path && { path: picture.path }) });
    if (!source) {
      this.toggle(false);
      return;
    }
    const dragged = Math.hypot(endX - startX, endY - startY) >= MIN_DRAG_PX;
    const part = dragged
      ? normalizedArea(img, startX, startY, endX, endY)
      : normalizedSpot(img, endX, endY);
    if (!part) {
      this.toggle(false);
      return;
    }
    const snapshot = renderMarkedSnapshot(img, part);
    const replyTo = {
      ...sourceReplyTo(source, part),
      ...(snapshot && { has_snapshot: true }),
    };
    this.#send({ call: "replyTo", replyTo, ...(snapshot && { snapshot }) });
    this.toggle(false);
    this.#onDone?.();
  }
}
