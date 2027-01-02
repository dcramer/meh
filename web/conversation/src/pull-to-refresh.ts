import { el } from "./dom.ts";

const REFRESH_AT_PX = 64;
const PULL_RATIO = 0.5;

interface Pull {
  x: number;
  y: number;
  retainedTarget: EventTarget;
}

export class PullToRefresh {
  readonly el = el("div", { class: "pull-to-refresh", hidden: true }, el("span", { class: "ring", label: "Updating" }));
  #box: HTMLElement;
  #isEnabled: () => boolean;
  #refresh: () => void;
  #start: Pull | null = null;
  #touch = new AbortController();
  #isReady = false;
  #isRefreshing = false;

  constructor(box: HTMLElement, isEnabled: () => boolean, refresh: () => void) {
    this.#box = box;
    this.#isEnabled = isEnabled;
    this.#refresh = refresh;
    box.addEventListener("touchstart", (event) => this.#begin(event), { passive: true });
  }

  finish() {
    this.#isRefreshing = false;
    this.el.classList.remove("is-refreshing");
    this.#show(0);
  }

  #begin({ touches, target }: TouchEvent) {
    this.#cancel();
    const canPull = touches.length === 1 && !this.#isRefreshing && this.#isEnabled() && this.#isAtEnd();
    if (!canPull) return;
    this.#start = { x: touches[0]!.clientX, y: touches[0]!.clientY, retainedTarget: target! };
    this.#touch = new AbortController();
    const given = { passive: true, signal: this.#touch.signal };
    target!.addEventListener("touchmove", (event) => this.#move(event as TouchEvent), given);
    target!.addEventListener("touchend", () => this.#release(), given);
    target!.addEventListener("touchcancel", () => this.#cancel(), given);
  }

  #move({ touches }: TouchEvent) {
    if (!this.#start) return;
    const up = this.#start.y - touches[0]!.clientY;
    const across = Math.abs(this.#start.x - touches[0]!.clientX);
    if (touches.length > 1 || across > Math.max(up, 10) || !this.#isAtEnd()) return this.#cancel();
    this.#show(Math.min(1, Math.max(0, (up * PULL_RATIO) / REFRESH_AT_PX)));
  }

  #release() {
    if (!this.#isReady) return this.#cancel();
    this.#start = null;
    this.#touch.abort();
    this.#isReady = false;
    this.#isRefreshing = true;
    this.#box.classList.remove("is-pulling");
    this.el.classList.add("is-refreshing");
    this.#refresh();
  }

  #cancel() {
    this.#start = null;
    this.#touch.abort();
    if (!this.#isRefreshing) this.#show(0);
  }

  #show(part: number) {
    this.#isReady = part === 1;
    this.el.hidden = part === 0;
    this.#box.classList.toggle("is-pulled", part > 0);
    this.#box.classList.toggle("is-pulling", part > 0 && this.#start !== null);
    for (const its of [this.el, this.#box]) its.style.setProperty("--pulled", String(part));
  }

  #isAtEnd(): boolean {
    const { scrollTop, scrollHeight, clientHeight } = this.#box;
    return scrollHeight - scrollTop - clientHeight <= 1;
  }
}
