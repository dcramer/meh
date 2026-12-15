// Keeps what you're reading still while things are added, removed or resized around it,
// and follows along only when you're at the bottom.

/** Close enough to the bottom to count as there. */
const NEAR = 48;

import type { Place } from "./bridge.ts";

export class Scroll {
  #box: HTMLElement;
  #log: HTMLElement;
  #following = true;
  #anchor: { node: Element; top: number } | null = null;
  #onFollow: (following: boolean) => void;
  #lastTop = 0;
  /** The size of the view it was last settled for. */
  #size = "";

  constructor(box: HTMLElement, log: HTMLElement, onFollow: (following: boolean) => void) {
    this.#box = box;
    this.#log = log;
    this.#onFollow = onFollow;
    box.addEventListener("scroll", () => this.#scrolled(), { passive: true });
    // Pictures, fonts and apps change size on their own time.
    const sizes = new ResizeObserver(() => this.settle());
    sizes.observe(log);
    sizes.observe(box);
  }

  get following(): boolean {
    return this.#following;
  }

  /** Call after every change. */
  settle() {
    if (this.#following) {
      this.#box.scrollTop = this.#box.scrollHeight;
    } else if (this.#anchor?.node.isConnected) {
      const moved = this.#anchor.node.getBoundingClientRect().top - this.#anchor.top;
      if (Math.abs(moved) >= 1) this.#box.scrollTop += moved;
    }
    this.#lastTop = this.#box.scrollTop;
    this.#size = this.#measure();
  }

  #measure(): string {
    return `${this.#box.clientWidth} ${this.#box.clientHeight}`;
  }

  /** Where you're reading, or null at the end. */
  get place(): Place | null {
    const node = this.#following ? null : (this.#anchor?.node ?? null);
    const key = node instanceof HTMLElement ? node.dataset.key : undefined;
    return key === undefined ? null : { key, offset: Math.round(this.#anchor!.top - this.#box.getBoundingClientRect().top) };
  }

  /** False if what was there isn't any more. */
  goTo({ key, offset }: Place): boolean {
    const node = [...this.#log.children].find((child) => child instanceof HTMLElement && child.dataset.key === key);
    if (!node) return false;
    this.#follow(false);
    const top = this.#box.getBoundingClientRect().top + offset;
    this.#box.scrollTop += node.getBoundingClientRect().top - top;
    this.#anchor = { node, top };
    this.#lastTop = this.#box.scrollTop;
    return true;
  }

  toBottom() {
    this.#follow(true);
    this.settle();
  }

  #scrolled() {
    // Everything moved because the view changed size. That wasn't you.
    if (this.#measure() !== this.#size) return this.settle();
    const { scrollTop, scrollHeight, clientHeight } = this.#box;
    const atBottom = scrollHeight - scrollTop - clientHeight <= NEAR;
    // Content growing under you also fires this. Only going up means you left.
    if (atBottom) this.#follow(true);
    else if (scrollTop < this.#lastTop - 1 || !this.#following) this.#follow(false);
    this.#lastTop = scrollTop;
    if (!this.#following) this.#anchor = this.#firstVisible();
  }

  #follow(following: boolean) {
    if (following === this.#following) return;
    this.#following = following;
    this.#onFollow(following);
  }

  /** Halving, because a long thread has thousands of these. */
  #firstVisible(): { node: Element; top: number } | null {
    const nodes = this.#log.children;
    let low = 0;
    let high = nodes.length - 1;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (nodes[middle]!.getBoundingClientRect().bottom > 0) high = middle;
      else low = middle + 1;
    }
    const node = nodes[low];
    return node ? { node, top: node.getBoundingClientRect().top } : null;
  }
}
