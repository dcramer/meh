import type { BlockKind } from "./block-spacing.ts";
import { el, inUse } from "./dom.ts";
import type { ViewContext } from "./item-view.ts";
import { arrive } from "./motion.ts";
import { type Anchor, SMALLEST_WINDOW, type Way } from "./scroll.ts";
import { TurnView, guess } from "./turn-view.ts";
import type { Item } from "./items.ts";
import type { Spot, Turns } from "./turns.ts";

const WINDOWS_DRAWN_AROUND = 1;
const DRAW_AHEAD_MS = 2;

interface Shown {
  at: number;
  view: TurnView;
  gap: number;
}

export class Conversation {
  readonly el = el("div", { class: "log" });
  #context: ViewContext;
  #turns: Turns | null = null;
  #heights: number[] = [];
  #shown: Shown[] = [];
  #width = 0;

  constructor(context: ViewContext) {
    this.#context = context;
    this.el.setAttribute("role", "log");
    this.el.setAttribute("aria-live", "off");
    this.el.setAttribute("aria-label", "Conversation");
  }

  show(turns: Turns) {
    this.#turns = turns;
    this.#shown = [];
    this.#width = this.el.clientWidth;
    this.#heights = turns.all.map((turn) => guess(turn, this.#width, this.#context.view, this.#context.opened));
    turns.changes();
    this.el.replaceChildren();
    if (turns.last) this.#build(turns.all.length - 1);
    this.#place();
  }

  foldOver(seq: number): HTMLElement | null {
    for (const { view } of this.#shown) {
      const fold = view.foldOver(seq);
      if (fold) return fold;
    }
    return null;
  }

  retake(turns: Turns) {
    const heights = new Map(this.#turns?.all.map((turn, at) => [turn.key, this.#heights[at]!]));
    const places = new Map(turns.all.map((turn, at) => [turn.key, at]));
    this.#turns = turns;
    turns.changes();
    this.#heights = turns.all.map((turn) => heights.get(turn.key) ?? guess(turn, this.#width, this.#context.view, this.#context.opened));
    this.#release(this.#shown.filter(({ view }) => !places.has(view.turn.key)));
    for (const shown of this.#shown) {
      shown.at = places.get(shown.view.turn.key)!;
      shown.view.take(turns.all[shown.at]!);
    }
    if (turns.last) this.#bring(turns.all.length - 1);
  }

  update(isKnown = false) {
    const all = this.#turns?.all ?? [];
    for (const turn of this.#turns?.changes() ?? []) {
      const at = all.lastIndexOf(turn);
      const isNew = at >= this.#heights.length;
      const view = isNew ? null : this.#at(at);
      if (view) view.sync(true);
      else this.#heights[at] = guess(turn, this.#width, this.#context.view, this.#context.opened);
      if (!isNew) continue;
      const { el } = this.#build(at, true);
      if (!isKnown) arrive(el);
    }
    this.#place();
    this.#measure();
  }

  tick(now: number) {
    for (const { view } of this.#shown) view.tick(now);
  }

  rename() {
    for (const { view } of this.#shown) view.rename();
  }

  fit() {
    for (const { view } of this.#shown) view.fit();
  }

  #indexOf(key: string): number {
    return this.#turns?.all.findLastIndex((turn) => turn.key === key || turn.items.some((item) => item.key === key)) ?? -1;
  }

  get lastKind(): BlockKind | null {
    return this.#shown.findLast(({ view }) => view.lastKind)?.view.lastKind ?? null;
  }

  wayTo(key: string): Way {
    const { top } = this.#box();
    const seen = this.#shown.find(({ view }) => view.el.getBoundingClientRect().bottom > top);
    return seen && this.#indexOf(key) > seen.at ? "down" : "up";
  }

  find(key: string): HTMLElement | null {
    const at = this.#indexOf(key);
    if (at < 0) return null;
    const view = this.#bring(at);
    return view.view(key) ?? view.el;
  }

  drawn(key: string): HTMLElement | null {
    const view = this.#at(this.#indexOf(key));
    return view?.view(key) ?? null;
  }

  firstBelow(until: number): Item | null {
    for (const { view } of this.#shown) {
      for (const node of view.nodes) {
        if (node.getBoundingClientRect().top < until) continue;
        const next = view.turn.items.find(({ key }) => key === node.dataset.key);
        if (next) return next;
      }
    }
    return null;
  }

  reveal(spot: Spot): HTMLElement {
    const view = this.#bring(this.#turns!.all.lastIndexOf(spot.turn));
    const target = view.reveal(spot);
    view.measure();
    return target;
  }

  first(): Anchor | null {
    const { top, bottom } = this.#box();
    const is = (node: Element) => node.getBoundingClientRect().bottom > top;
    const firstOf = (nodes: HTMLElement[]) => nodes[halve(nodes.length, (i) => is(nodes[i]!))];
    const seen = this.#shown.slice(halve(this.#shown.length, (i) => is(this.#shown[i]!.view.el))).map(({ view }) => view);
    const [view] = seen;
    if (!view) return null;
    const steady = seen.map(({ steady }) => firstOf(steady)).find((node) => node);
    const isSeen = steady && steady.getBoundingClientRect().top < bottom;
    const any = seen.map(({ nodes }) => firstOf(nodes)).find((node) => node);
    const node = isSeen ? steady : (any && any.getBoundingClientRect().top < bottom ? any : view.el);
    return { node, top: node.getBoundingClientRect().top };
  }

  #box = () => this.el.closest(".scroll")!.getBoundingClientRect();

  fill(settle: () => void): boolean {
    const { top, bottom, height } = this.#box();
    if (!height || !this.#shown.length) return false;
    if (this.#widthChanged()) settle();
    const margin = WINDOWS_DRAWN_AROUND * Math.max(height, SMALLEST_WINDOW);
    const end = performance.now() + DRAW_AHEAD_MS;
    let far = this.#far(top - 2 * margin, bottom + 2 * margin);
    for (;;) {
      const near = this.#missing(top - margin, bottom + margin);
      if (!near.length && !far.length) return false;
      const seen = near.filter((spot) => spot.bottom > top && spot.top < bottom);
      if (!seen.length && !far.length && performance.now() >= end) return true;
      const next = seen.length ? seen : near.toSorted((a, b) => away(a, top, bottom) - away(b, top, bottom)).slice(0, 1);
      this.#release(far);
      far = [];
      for (const { at } of next) this.#build(at);
      this.#place();
      this.#measure();
      settle();
    }
  }

  #missing(from: number, to: number): { at: number; top: number; bottom: number }[] {
    const found: { at: number; top: number; bottom: number }[] = [];
    let before = -1;
    for (const { at, view, gap } of this.#shown) {
      if (gap) {
        const end = view.el.getBoundingClientRect().top;
        let top = end - gap;
        if (end > from && top < to) {
          for (let i = before + 1; i < at; i++) {
            const bottom = top + this.#heights[i]!;
            if (bottom > from && top < to) found.push({ at: i, top, bottom });
            top = bottom;
          }
        }
      }
      before = at;
    }
    return found;
  }

  #far(from: number, to: number): Shown[] {
    const last = this.#shown.at(-1);
    return this.#shown.filter((shown) => {
      if (shown === last) return false;
      const { top, bottom, height } = shown.view.el.getBoundingClientRect();
      if ((bottom >= from && top <= to) || inUse(shown.view.el)) return false;
      this.#heights[shown.at] = height;
      return true;
    });
  }

  #release(far: Shown[]) {
    if (!far.length) return;
    for (const { view } of far) {
      this.#context.frames.release(view.el);
      this.#context.mermaid?.renderer.release(view.el);
      view.el.remove();
    }
    this.#shown = this.#shown.filter((shown) => !far.includes(shown));
  }

  #widthChanged(): boolean {
    const width = this.el.clientWidth;
    if (width === this.#width) return false;
    this.#width = width;
    this.#heights = this.#heights.map((_, at) => guess(this.#turns!.all[at]!, width, this.#context.view, this.#context.opened));
    this.fit();
    this.#place();
    return true;
  }

  #at(at: number): TurnView | undefined {
    return this.#shown.find((shown) => shown.at === at)?.view;
  }

  #bring(at: number): TurnView {
    const view = this.#at(at) ?? this.#build(at);
    this.#place();
    this.#measure();
    return view;
  }

  #build(at: number, news = false): TurnView {
    const view = new TurnView(this.#turns!.all[at]!, this.#context);
    view.sync(news);
    const after = this.#shown.findIndex((shown) => shown.at > at);
    this.el.insertBefore(view.el, after < 0 ? null : this.#shown[after]!.view.el);
    this.#shown.splice(after < 0 ? this.#shown.length : after, 0, { at, view, gap: 0 });
    return view;
  }

  #place() {
    let before = -1;
    for (const shown of this.#shown) {
      let gap = 0;
      for (let i = before + 1; i < shown.at; i++) gap += this.#heights[i]!;
      if (gap !== shown.gap) shown.view.el.style.marginTop = `${(shown.gap = gap)}px`;
      before = shown.at;
    }
  }

  #measure() {
    for (const { view } of this.#shown) view.measure();
  }
}

const away = (spot: { top: number; bottom: number }, top: number, bottom: number) => Math.max(spot.top - bottom, top - spot.bottom);

function halve(length: number, is: (i: number) => boolean): number {
  let low = 0;
  let high = length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (is(middle)) high = middle;
    else low = middle + 1;
  }
  return low;
}
