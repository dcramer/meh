import type { Point } from "./zoom.ts";

const STILL_A_TAP_PX = 6;
const SECOND_TAP_MS = 350;
const SECOND_TAP_PX = 30;
const JUST_NOW_MS = 80;
const FLICK_PX_PER_MS = 0.4;
const FAR_ENOUGH_ACROSS = 0.3;
const FAR_ENOUGH_DOWN_PX = 120;

export type Does = {
  isWhole(): boolean;
  press(on: Element, at: Point): void;
  pressTwice(on: Element, at: Point): void;
  move(by: Point): void;
  pinchBegins(): void;
  pinch(by: number, around: Point, moved: Point): void;
  swipe(across: number): void;
  pull(down: number): void;
  letGo(then: { go?: -1 | 1; closes?: boolean }): void;
};

type Doing = "nothing" | "tap" | "move" | "pinch" | "swipe" | "pull";
type Seen = Point & { ms: number };

export class Hands {
  #stage: HTMLElement;
  #does: Does;
  #down = new Map<number, Point>();
  #doing: Doing = "nothing";
  #from: Point = { x: 0, y: 0 };
  #pressedMs = 0;
  #on: Element;
  #lately: Seen[] = [];
  #tapped: Seen | null = null;

  constructor(stage: HTMLElement, does: Does) {
    this.#stage = this.#on = stage;
    this.#does = does;
    stage.addEventListener("pointerdown", (event) => this.#pressed(event));
    stage.addEventListener("pointermove", (event) => this.#moved(event));
    stage.addEventListener("pointerup", (event) => this.#lifted(event));
    stage.addEventListener("pointercancel", (event) => this.#lost(event));
    stage.addEventListener("touchstart", (event) => this.#isSoonAfterATap(event) && event.preventDefault(), { passive: false });
  }

  get areDown(): boolean {
    return this.#down.size > 0;
  }

  forget() {
    this.#down.clear();
    this.#doing = "nothing";
    this.#tapped = null;
  }

  place({ clientX, clientY }: { clientX: number; clientY: number }): Point {
    const { x, y, width, height } = this.#stage.getBoundingClientRect();
    return { x: clientX - x - width / 2, y: clientY - y - height / 2 };
  }

  #isSoonAfterATap({ target, timeStamp }: Event): boolean {
    return !!this.#tapped && timeStamp - this.#tapped.ms < SECOND_TAP_MS && !(target as Element).closest("button");
  }

  #pressed(event: PointerEvent) {
    const on = event.target as Element;
    if (event.button || on.closest("button")) return;
    this.#stage.setPointerCapture(event.pointerId);
    const at = this.place(event);
    this.#down.set(event.pointerId, at);
    if (this.#down.size > 1) {
      if (this.#doing === "swipe" || this.#doing === "pull") this.#does.letGo({});
      this.#doing = "pinch";
      this.#does.pinchBegins();
      return;
    }
    this.#doing = "tap";
    this.#on = on;
    this.#from = at;
    this.#pressedMs = event.timeStamp;
    this.#lately = [];
  }

  #moved(event: PointerEvent) {
    const before = this.#down.get(event.pointerId);
    if (!before) return;
    const at = this.place(event);
    this.#down.set(event.pointerId, at);
    const moved = { x: at.x - before.x, y: at.y - before.y };
    if (this.#doing === "pinch") return this.#pinched(event.pointerId, before, at, moved);
    this.#lately = [...this.#lately.filter(({ ms }) => event.timeStamp - ms < JUST_NOW_MS), { ...at, ms: event.timeStamp }];
    if (this.#doing === "tap") {
      const far = { x: at.x - this.#from.x, y: at.y - this.#from.y };
      if (Math.hypot(far.x, far.y) < STILL_A_TAP_PX) return;
      this.#doing = this.#begins(far, event.pointerType !== "mouse");
      if (this.#doing !== "move") this.#from = at;
    }
    if (this.#doing === "move") this.#does.move(moved);
    else if (this.#doing === "swipe") this.#does.swipe(at.x - this.#from.x);
    else if (this.#doing === "pull") this.#does.pull(Math.max(0, at.y - this.#from.y));
  }

  #begins(far: Point, isTouch: boolean): Doing {
    if (!this.#does.isWhole()) return "move";
    if (!isTouch) return "nothing";
    if (Math.abs(far.x) > Math.abs(far.y)) return "swipe";
    return far.y > 0 ? "pull" : "nothing";
  }

  #pinched(id: number, before: Point, at: Point, moved: Point) {
    const [other, ...more] = [...this.#down].filter(([one]) => one !== id).map(([, place]) => place);
    if (!other || more.length) return;
    const apart = (one: Point) => Math.max(1, Math.hypot(one.x - other.x, one.y - other.y));
    this.#does.pinch(apart(at) / apart(before), { x: (before.x + other.x) / 2, y: (before.y + other.y) / 2 }, { x: moved.x / 2, y: moved.y / 2 });
  }

  #lifted(event: PointerEvent) {
    if (!this.#down.delete(event.pointerId)) return;
    const did = this.#doing;
    if (this.#down.size) {
      if (this.#down.size === 1) this.#doing = this.#does.isWhole() ? "nothing" : "move";
      return;
    }
    this.#doing = "nothing";
    const at = this.place(event);
    if (did === "tap") return this.#tap(at, event);
    if (did === "nothing") return;
    const speed = this.#speed(at, event.timeStamp);
    if (did === "swipe") this.#does.letGo(this.#swiped(at.x - this.#from.x, speed.x));
    else if (did === "pull") this.#does.letGo({ closes: speed.y >= 0 && (at.y - this.#from.y > FAR_ENOUGH_DOWN_PX || speed.y > FLICK_PX_PER_MS) });
    else this.#does.letGo({});
  }

  #lost({ pointerId }: PointerEvent) {
    if (!this.#down.delete(pointerId) || this.#down.size) return;
    this.#doing = "nothing";
    this.#does.letGo({});
  }

  #tap(at: Point, { pointerType, timeStamp: ms }: PointerEvent) {
    if (pointerType === "mouse") return this.#does.press(this.#on, at);
    const first = this.#tapped;
    const isSecond = first && this.#pressedMs - first.ms < SECOND_TAP_MS && Math.hypot(at.x - first.x, at.y - first.y) < SECOND_TAP_PX;
    this.#tapped = isSecond ? null : { ...at, ms };
    if (isSecond) this.#does.pressTwice(this.#on, at);
  }

  #swiped(across: number, speed: number): { go?: -1 | 1 } {
    const isFar = Math.abs(across) > this.#stage.clientWidth * FAR_ENOUGH_ACROSS;
    const isFlick = Math.abs(speed) > FLICK_PX_PER_MS;
    const way = isFlick ? speed : across;
    if (!(isFar || isFlick) || way * across < 0) return {};
    return { go: way < 0 ? 1 : -1 };
  }

  #speed(at: Point, now: number): Point {
    const first = this.#lately.find(({ ms }) => now - ms < JUST_NOW_MS);
    const ms = first ? now - first.ms : 0;
    return first && ms ? { x: (at.x - first.x) / ms, y: (at.y - first.y) / ms } : { x: 0, y: 0 };
  }
}
