import type { Place } from "./proto.ts";

export const SMALLEST_WINDOW = 100;
const NEAR_BOTTOM_PX = 48;
const ROUNDING_PX = 0.9;
const STILL_MS = 150;
const SCROLL_UP_HOLD_MS = 500;
const IN_SIGHT_PX = 64;
const BELOW_THE_FADE_PX = 20;

export type Way = "up" | "down";

export interface Anchor {
  node: Element;
  top: number;
}

export interface Reader {
  first(): Anchor | null;
  wayToUndrawn(): Way;
  moved(): void;
  followed(): void;
}

export class Scroll {
  #box: HTMLElement;
  #above: HTMLElement;
  #reader: Reader;
  #following = true;
  #anchor: Anchor | null = null;
  #lastTop = 0;
  #settledSize = "";
  #isTouched = false;
  #isGliding = false;
  #slack = 0;
  #scrolledAt = -STILL_MS;
  #scrolledUpAt = -SCROLL_UP_HOLD_MS;
  #endAtScrollUp = 0;
  #settleTimer = 0;
  #waiting: (() => void)[] = [];
  #resting = 0;
  #checking = 0;
  #paused = false;
  covered = 0;

  constructor(box: HTMLElement, content: HTMLElement, above: HTMLElement, reader: Reader) {
    this.#box = box;
    this.#above = above;
    this.#reader = reader;
    box.addEventListener("scroll", () => this.#scrolled(), { passive: true });
    box.addEventListener("touchstart", (touch) => this.#touched(touch.target!), { passive: true });
    const sizes = new ResizeObserver(() => {
      if (this.#paused) return;
      this.settle();
      this.#reader.moved();
    });
    sizes.observe(content);
    sizes.observe(box);
  }

  get paused(): boolean {
    return this.#paused;
  }

  set paused(on: boolean) {
    this.#paused = on;
  }

  get following(): boolean {
    return this.#following;
  }

  get isHeld(): boolean {
    return performance.now() < this.#scrolledUpAt + SCROLL_UP_HOLD_MS;
  }

  isReading(node: Element): boolean {
    return !this.#following && this.sees(node);
  }

  sees(node: Element): boolean {
    const { top, bottom } = node.getBoundingClientRect();
    const box = this.#box.getBoundingClientRect();
    return bottom > box.top && top < box.bottom;
  }

  wayTo(node: Element): Way | null {
    if (!node.isConnected) return this.#reader.wayToUndrawn();
    const { top, bottom, height } = node.getBoundingClientRect();
    const box = this.#box.getBoundingClientRect();
    const enough = Math.min(IN_SIGHT_PX, height);
    if (top > box.bottom - this.covered - enough) return "down";
    return bottom < box.top + enough ? "up" : null;
  }

  settle() {
    if (this.#paused) return;
    const holdMs = this.#viewSize() === this.#settledSize ? this.#trackScrollUp() : 0;
    if (this.#following) {
      if (holdMs > 0) this.#scheduleSettle(holdMs);
      else if (!this.#isGliding) this.#box.scrollTop = this.#box.scrollHeight;
    } else if (this.#anchor?.node.isConnected) {
      const by = this.#box.scrollTop - this.#lastTop;
      if (by > 0 || !this.#atBottom()) this.#anchor.top -= by;
      const { node, top } = this.#anchor;
      this.#takeBack(node.getBoundingClientRect().top - top);
      if (this.#holdsBadly(node)) this.#anchor = this.#reader.first();
    } else this.#anchor = this.#reader.first();
    this.#lastTop = this.#box.scrollTop;
    this.#settledSize = this.#viewSize();
  }

  catchUp() {
    this.#scrolledUpAt = -SCROLL_UP_HOLD_MS;
    this.settle();
  }

  resize(change: () => void) {
    if (this.#paused) return change();
    this.settle();
    change();
    this.#lastTop = this.#box.scrollTop;
    this.settle();
  }

  #trackScrollUp(): number {
    const { scrollTop, scrollHeight, clientHeight } = this.#box;
    const now = performance.now();
    if (scrollTop > this.#lastTop && this.#atBottom()) this.#scrolledUpAt = -SCROLL_UP_HOLD_MS;
    else if (scrollTop < this.#lastTop && !this.#atBottom(ROUNDING_PX)) {
      if (!this.isHeld) this.#endAtScrollUp = scrollHeight - clientHeight;
      this.#scrolledUpAt = now;
      if (!this.#atBottom() && scrollTop < this.#endAtScrollUp - NEAR_BOTTOM_PX) this.#follow(false);
    }
    return this.#scrolledUpAt + SCROLL_UP_HOLD_MS - now;
  }

  #scheduleSettle(ms: number) {
    clearTimeout(this.#settleTimer);
    this.#settleTimer = window.setTimeout(() => this.settle(), ms);
  }

  #takeBack(moved: number) {
    if (Math.abs(moved) < 1) return;
    if (this.#isGliding) this.#leave(this.#slack - Math.round(moved));
    else this.#box.scrollTop += moved;
  }

  #leave(slack: number) {
    if (slack === this.#slack) return;
    this.#slack = slack;
    this.#above.style.marginTop = slack ? `${slack}px` : "";
  }

  #land() {
    this.#isGliding = false;
    const slack = this.#slack;
    this.#leave(0);
    if (slack) this.#box.scrollTop -= slack;
    if (this.#following) {
      this.#lastTop = this.#box.scrollTop;
      this.catchUp();
    } else this.#anchor = this.#reader.first();
    this.#lastTop = this.#box.scrollTop;
  }

  #atBottom(within = NEAR_BOTTOM_PX): boolean {
    const { scrollTop, scrollHeight, clientHeight } = this.#box;
    return scrollHeight - scrollTop - clientHeight <= within;
  }

  #holdsBadly(node: Element): boolean {
    const { top, bottom } = node.getBoundingClientRect();
    const { top: start, bottom: end, height } = this.#box.getBoundingClientRect();
    return bottom <= start || (height >= SMALLEST_WINDOW && top >= end) || (top < start && node.matches(".turn"));
  }

  keep(node: Element, change: () => void, isGrowing = false) {
    if (this.#paused) return change();
    if (isGrowing && this.#following) {
      this.resize(change);
      return this.#reader.moved();
    }
    const { top } = node.getBoundingClientRect();
    change();
    this.#lastTop = this.#box.scrollTop;
    this.#anchor = { node, top };
    this.#following = false;
    this.settle();
    this.#following = this.#atBottom();
    this.#reader.followed();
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
    this.#land();
    this.#follow(false);
    const top = this.#box.getBoundingClientRect().top + offset;
    this.#box.scrollTop += node.getBoundingClientRect().top - top;
    this.#anchor = { node, top };
    this.#lastTop = this.#box.scrollTop;
  }

  toBottom() {
    this.#follow(true);
    this.#land();
  }

  bring(node: Element) {
    this.toBottom();
    this.startAt(node);
  }

  startAt(node: Element) {
    const isCut = node.getBoundingClientRect().top < this.#box.getBoundingClientRect().top;
    if (this.#following && isCut) this.goTo(node, BELOW_THE_FADE_PX);
  }

  get room(): number {
    return this.#box.clientHeight - this.covered;
  }

  whenStill(change: () => void) {
    this.#waiting.push(change);
    this.#rest();
  }

  forgetWaiting() {
    this.#waiting = [];
  }

  #touched(target: EventTarget) {
    this.#isTouched = true;
    const lifted = (touch: Event) => {
      if ((touch as TouchEvent).touches.length) return;
      this.#isTouched = false;
      this.#scrolledAt = performance.now();
      for (const end of ["touchend", "touchcancel"]) target.removeEventListener(end, lifted);
      this.#rest();
    };
    for (const end of ["touchend", "touchcancel"]) target.addEventListener(end, lifted);
  }

  #rest() {
    clearTimeout(this.#resting);
    cancelAnimationFrame(this.#checking);
    if (this.#isTouched || !(this.#isGliding || this.#waiting.length)) return;
    const left = this.#scrolledAt + STILL_MS - performance.now();
    if (left > 0) {
      this.#resting = window.setTimeout(() => this.#rest(), left);
      return;
    }
    const { scrollTop } = this.#box;
    this.#checking = requestAnimationFrame(() => {
      if (this.#box.scrollTop !== scrollTop) this.#scrolledAt = performance.now();
      if (this.#isTouched || this.#scrolledAt + STILL_MS > performance.now()) return this.#rest();
      if (this.#isGliding) this.#land();
      for (const change of this.#waiting.splice(0)) change();
    });
  }

  #scrolled() {
    if (this.#paused) return;
    this.#scrolledAt = performance.now();
    if (this.#isTouched) this.#isGliding = true;
    if (this.#viewSize() !== this.#settledSize) this.settle();
    else {
      this.#trackScrollUp();
      if (this.#atBottom()) this.#follow(true);
      if (!this.#following) this.#youMoved(this.#box.scrollTop - this.#lastTop);
      this.#lastTop = this.#box.scrollTop;
    }
    if (this.#slack > this.#box.scrollTop) this.#land();
    this.#reader.moved();
  }

  #youMoved(by: number) {
    if (this.#anchor?.node.isConnected) {
      this.#takeBack(this.#anchor.node.getBoundingClientRect().top - (this.#anchor.top - by));
      if (!by) return;
    }
    this.#anchor = this.#reader.first();
  }

  #follow(following: boolean) {
    if (following) this.#anchor = null;
    if (following === this.#following) return;
    this.#following = following;
    this.#reader.followed();
  }
}
