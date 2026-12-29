import { thumbHashToDataURL } from "thumbhash";
import { el } from "./dom.ts";
import { target } from "./markdown.ts";
import { address, ask, blobUrl, fileUrl, isCleared, wasCleared, wentWithThread } from "./media-store.ts";
import type { Block, MediaIs, Size } from "./proto.ts";
import { bytes } from "./formatters.ts";

export type Trouble = "cleared" | "no preview" | "not now";
export type Apart = { key: string; bytes: number; preview: string; light: string; original: string };
type Drawn = (was: { what: MediaIs; ms: number; wasHere: boolean }) => void;
type Came = { src: string } | { trouble: Trouble };

const STATUS: Record<number, Trouble> = { 410: "cleared", 422: "no preview" };
const BEFORE_ITS_SEEN = "800px 0px";

const here = new Set<string>();
const asking = new Map<string, Promise<Came>>();
let loads = 0;
let says: Drawn = () => {};

export const tellsWhenDrawn = (how: Drawn) => void (says = how);
export const tellDrawn: Drawn = (was) => says(was);

export function areHere(keys: Iterable<string>) {
  loads++;
  asking.clear();
  here.clear();
  for (const key of keys) here.add(key);
}

const looksOf = (block: Block) => (block.type === "image" || block.type === "resource" ? block : null);

export function apart(block: Block, path?: string): Apart | null {
  if (block.type === "resource_link") {
    const to = target(block.uri);
    const resolved = path ?? (to && "path" in to ? to.path : null);
    if (!resolved) return null;
    const original = fileUrl(resolved);
    return { key: original, bytes: block.bytes ?? 0, preview: original, light: original, original };
  }
  const its = looksOf(block);
  if (!its || !("blob" in its.data)) return null;
  const { id: blob, bytes } = its.data.blob;
  const original = blobUrl(its.data, its.mark);
  const version = (name: string) => original.replace("/blob/", `/${name}/`);
  return { key: its.mark ?? blob, bytes, preview: version("preview"), light: version("light"), original };
}

export function comesFromHere(block: Block) {
  const its = apart(block);
  if (its) here.add(its.key);
}

export function isPictureCleared(block: Block): boolean {
  const its = apart(block);
  return wentWithThread(block) || (!!its && isCleared(its.original));
}

const seen = new WeakMap<Element, () => void>();
let watches: IntersectionObserver | undefined;

export function whenSeen(node: Element, act: () => void) {
  const margins = { rootMargin: BEFORE_ITS_SEEN, scrollMargin: BEFORE_ITS_SEEN } as IntersectionObserverInit;
  watches ??= new IntersectionObserver((all) => {
    for (const { isIntersecting, target } of all) {
      if (!isIntersecting) continue;
      watches!.unobserve(target);
      seen.get(target)?.();
    }
  }, margins);
  seen.set(node, act);
  watches.observe(node);
}

function askOnce(its: Apart): Promise<Came> {
  const going = asking.get(its.key);
  if (going) return going;
  const asked = previewOf(its).finally(() => asking.get(its.key) === asked && asking.delete(its.key));
  asking.set(its.key, asked);
  return asked;
}

export async function findsIfCleared(block: Block): Promise<boolean> {
  const its = wentWithThread(block) ? null : apart(block);
  if (its && !here.has(its.key)) await askOnce(its);
  return isPictureCleared(block);
}

async function previewOf({ key, preview, original }: Apart): Promise<Came> {
  if (isCleared(original)) return { trouble: "cleared" };
  const load = loads;
  const { status, body } = await ask(preview);
  if (!body) {
    const trouble = STATUS[status] ?? "not now";
    if (trouble === "cleared") wasCleared(original);
    return { trouble };
  }
  const src = await asDataUrl(body);
  if (!src) return { trouble: "not now" };
  if (load === loads) here.add(key);
  return { src };
}

export function asDataUrl(blob: Blob): Promise<string | null> {
  return new Promise((done) => {
    const reader = new FileReader();
    reader.onload = () => done(reader.result as string);
    reader.onerror = () => done(null);
    reader.readAsDataURL(blob);
  });
}

function blurOf(hash: string | undefined): HTMLImageElement | null {
  if (!hash) return null;
  try {
    const image = el("img", { class: "blur" });
    image.src = thumbHashToDataURL(Uint8Array.from(atob(hash), (char) => char.charCodeAt(0)));
    return image;
  } catch {
    return null;
  }
}

export class PictureView {
  readonly el = el("span", { class: "pic" });
  readonly apart: Apart | null;
  isOriginal = false;
  #block: Block;
  #alt: string;
  #found: (trouble: Trouble) => void;
  #resized: () => void;
  #natural: Size | null;

  constructor(block: Block, does: { alt?: string; path?: string; waits?: boolean; found?(trouble: Trouble): void; resized?(): void } = {}) {
    this.#block = block;
    this.#alt = does.alt ?? "";
    this.#found = does.found ?? (() => {});
    this.#resized = does.resized ?? (() => {});
    this.apart = apart(block, does.path);
    this.#natural = looksOf(block)?.size ?? null;
    this.#shape();
    const isHere = !this.apart || here.has(this.apart.key);
    const blur = isHere ? null : blurOf(looksOf(block)?.thumbhash);
    if (blur) {
      blur.alt = this.#alt;
      this.el.append(blur);
    }
    if (does.waits) whenSeen(this.el, () => void this.bring());
    else void this.bring();
  }

  get natural(): Size | null {
    return this.#natural;
  }

  async bring() {
    const began = performance.now();
    const its = this.apart;
    if (!its) {
      const block = looksOf(this.#block);
      if (!block) return this.#found("not now");
      this.isOriginal = await this.#draw(address(block.mime, block.data), false);
      if (!this.isOriginal) this.#found("not now");
      return;
    }
    if (here.has(its.key) && !isCleared(its.original)) {
      if (await this.#draw(its.preview, false, its.preview === its.original)) return says({ what: "preview", ms: performance.now() - began, wasHere: true });
      here.delete(its.key);
    }
    const came = await askOnce(its);
    if (this.isOriginal) return;
    if ("trouble" in came) {
      if (came.trouble === "no preview") this.#saysItsSize(its.bytes);
      return this.#found(came.trouble);
    }
    if (await this.#draw(came.src, true, its.preview === its.original)) says({ what: "preview", ms: performance.now() - began, wasHere: false });
    else this.#found("not now");
  }

  async becomesOriginal(): Promise<boolean> {
    if (!this.apart) return this.isOriginal;
    return this.#draw(this.apart.original, this.el.childElementCount > 0, true);
  }

  #saysItsSize(size: number) {
    this.el.querySelector(".how-big")?.remove();
    this.el.append(el("span", { class: "how-big" }, bytes(size)));
  }

  async #draw(src: string, fades: boolean, isOriginal = false): Promise<boolean> {
    const image = el("img", { class: fades ? "fades" : "" });
    image.alt = this.#alt;
    image.draggable = false;
    image.decoding = "async";
    image.src = src;
    const isThere = await image.decode().then(() => true, () => false);
    if (!isThere || (this.isOriginal && !isOriginal)) return isThere;
    if (isOriginal) this.isOriginal = true;
    this.#seesAs({ width: image.naturalWidth, height: image.naturalHeight }, isOriginal || !this.apart);
    const under = [...this.el.childNodes];
    this.el.append(image);
    await Promise.allSettled(image.getAnimations().map((animation) => animation.finished));
    for (const node of under) node.remove();
    return true;
  }

  #seesAs(image: Size, isOriginal: boolean) {
    if (!image.width || !image.height) return;
    const was = this.#natural;
    if (!was || isOriginal) this.#natural = image;
    else if (was.width > was.height !== image.width > image.height) this.#natural = { width: was.height, height: was.width };
    if (was?.width === this.#natural!.width && was.height === this.#natural!.height) return;
    this.#shape();
    this.#resized();
  }

  #shape() {
    const size = this.#natural;
    this.el.classList.toggle("unsized", !size);
    if (!size) return;
    this.el.style.setProperty("--ratio", String(size.width / size.height));
    this.el.style.setProperty("--wide", `${size.width}px`);
  }
}
