import type { Place } from "./bridge.ts";

const NEAR_BOTTOM_PX = 48;

export interface Anchor {
  node: Element;
  top: number;
}

export interface Reader {
  first(): Anchor | null;
  moved(): void;
  followed(following: boolean): void;
}

export class Scroll {
  #box: HTMLElement;
  #reader: Reader;
  #following = true;
  #anchor: Anchor | null = null;
  #lastTop = 0;
  #settledSize = "";

  constructor(box: HTMLElement, content: HTMLElement, reader: Reader) {
    this.#box = box;
    this.#reader = reader;
    box.addEventListener("scroll", () => this.#scrolled(), { passive: true });
    const sizes = new ResizeObserver(() => {
      this.settle();
      this.#reader.moved();
    });
    sizes.observe(content);
    sizes.observe(box);
  }

  get following(): boolean {
    return this.#following;
  }

  isReading(node: Element): boolean {
    return !this.#following && this.sees(node);
  }

  sees(node: Element): boolean {
    const { top, bottom } = node.getBoundingClientRect();
    const box = this.#box.getBoundingClientRect();
    return bottom > box.top && top < box.bottom;
  }

  settle() {
    if (this.#following && this.#viewSize() === this.#settledSize && this.#youWentUp()) this.#follow(false);
    if (this.#following) {
      this.#box.scrollTop = this.#box.scrollHeight;
    } else if (this.#anchor?.node.isConnected) {
      const { node, top } = this.#anchor;
      const moved = node.getBoundingClientRect().top - top;
      if (Math.abs(moved) >= 1) this.#box.scrollTop += moved;
      if (this.#holdsBadly(node)) this.#anchor = this.#reader.first();
    } else this.#anchor = this.#reader.first();
    this.#lastTop = this.#box.scrollTop;
    this.#settledSize = this.#viewSize();
  }

  resize(change: () => void) {
    this.settle();
    change();
    this.settle();
  }

  #youWentUp(): boolean {
    return this.#box.scrollTop < this.#lastTop - 1 && !this.#atBottom();
  }

  #atBottom(): boolean {
    const { scrollTop, scrollHeight, clientHeight } = this.#box;
    return scrollHeight - scrollTop - clientHeight <= NEAR_BOTTOM_PX;
  }

  #holdsBadly(node: Element): boolean {
    const { top, bottom } = node.getBoundingClientRect();
    const start = this.#box.getBoundingClientRect().top;
    return bottom <= start || (top < start && node.matches(".turn"));
  }

  keep(node: Element, change: () => void, isGrowing = false) {
    if (isGrowing && this.#following) {
      this.resize(change);
      return this.#reader.moved();
    }
    const { top } = node.getBoundingClientRect();
    change();
    this.#anchor = { node, top };
    this.#following = false;
    this.settle();
    this.#following = this.#atBottom();
    this.#reader.followed(this.#following);
    this.#reader.moved();
  }

  #viewSize(): string {
    return `${this.#box.clientWidth} ${this.#box.clientHeight}`;
  }

  get place(): Place | null {
    const node = this.#following ? null : this.#anchor?.node.closest<HTMLElement>("[data-key]");
    if (!node?.isConnected) return null;
    const { top } = node.getBoundingClientRect();
    return { key: node.dataset.key!, offset: Math.round(top - this.#box.getBoundingClientRect().top) };
  }

  goTo(node: Element, offset: number) {
    this.#follow(false);
    const top = this.#box.getBoundingClientRect().top + offset;
    this.#box.scrollTop += node.getBoundingClientRect().top - top;
    this.#anchor = { node, top };
    this.#lastTop = this.#box.scrollTop;
  }

  toBottom() {
    this.#follow(true);
    this.settle();
  }

  #scrolled() {
    if (this.#viewSize() !== this.#settledSize) this.settle();
    else {
      if (this.#atBottom()) this.#follow(true);
      else if (this.#youWentUp()) this.#follow(false);
      if (!this.#following) this.#youMoved(this.#box.scrollTop - this.#lastTop);
      this.#lastTop = this.#box.scrollTop;
    }
    this.#reader.moved();
  }

  #youMoved(by: number) {
    if (this.#anchor?.node.isConnected) {
      const off = this.#anchor.node.getBoundingClientRect().top - (this.#anchor.top - by);
      if (Math.abs(off) >= 1) this.#box.scrollTop += off;
    }
    this.#anchor = this.#reader.first();
  }

  #follow(following: boolean) {
    if (following) this.#anchor = null;
    if (following === this.#following) return;
    this.#following = following;
    this.#reader.followed(following);
  }
}
