import type { AppReply, BlockRef, Call, FrameOf, Host, Look } from "../proto.ts";
import type { Framed } from "./iframe-card.ts";

export type AppMethod = Extract<Call, { call: "app" }>["method"];

export type Given = { address: Promise<string | null>; leave(): void };

export interface Around {
  readonly look: Look;
  readonly host: Host;
  frame(of: FrameOf): Given;
  callApp(ref: BlockRef, method: AppMethod, params: unknown): Promise<AppReply>;
  openLink(url: string): void;
  openWhole(ref: BlockRef, inTab?: boolean): void;
}

export const keyOf = ({ seq, index }: BlockRef) => `${seq}/${index}`;

export class Frames {
  readonly around: Around;
  readonly heights = new Map<string, number>();
  readonly unfolded = new Set<string>();
  #all = new Map<Element, Framed>();
  #seen: IntersectionObserver;

  constructor(around: Around) {
    this.around = around;
    this.#seen = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) this.#all.get(entry.target)?.seen(entry.isIntersecting);
      },
      { rootMargin: "100px 0px" },
    );
    window.addEventListener("message", (event) => {
      for (const frame of this.#all.values()) {
        if (frame.owns(event.source)) frame.hears(event.data);
      }
    });
  }

  show(frame: Framed): HTMLElement {
    frame.begin();
    this.#all.set(frame.el, frame);
    this.#seen.observe(frame.el);
    return frame.el;
  }

  unfold(ref: BlockRef) {
    const key = keyOf(ref);
    if (!this.unfolded.delete(key)) this.unfolded.add(key);
    for (const frame of this.#all.values()) frame.fit();
  }

  release(from: Element) {
    for (const [node, frame] of this.#all) {
      if (!from.contains(node)) continue;
      this.#seen.unobserve(node);
      frame.stop();
      this.#all.delete(node);
    }
  }

  changed() {
    for (const frame of this.#all.values()) frame.changed();
  }

  clear() {
    for (const [node, frame] of this.#all) {
      this.#seen.unobserve(node);
      frame.stop();
    }
    this.#all.clear();
    this.heights.clear();
    this.unfolded.clear();
  }
}
