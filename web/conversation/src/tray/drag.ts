import { slide } from "../motion.ts";

const LIFTS_AFTER_PX = 4;
const NEAR_EDGE_PX = 20;
const SCROLL_STEP_PX = 8;

interface Held {
  row: HTMLElement;
  pointer: number;
  y: number;
}

interface Lifted {
  rows: HTMLElement[];
  tops: number[];
  heights: number[];
  from: number;
  to: number;
  scrolled: number;
}

export class Drag {
  #list: HTMLElement;
  #canMove: (row: HTMLElement) => boolean;
  #drop: (row: HTMLElement, before: Element | null) => void;
  #changed: () => void;
  #held: Held | null = null;
  #lifted: Lifted | null = null;

  constructor(list: HTMLElement, canMove: (row: HTMLElement) => boolean, drop: (row: HTMLElement, before: Element | null) => void, changed: () => void) {
    this.#list = list;
    this.#canMove = canMove;
    this.#drop = drop;
    this.#changed = changed;
    list.addEventListener("pointerdown", (event) => this.#press(event));
    list.addEventListener("pointermove", (event) => this.#move(event));
    list.addEventListener("pointerup", () => this.#release());
    list.addEventListener("pointercancel", () => this.cancel());
    list.addEventListener("lostpointercapture", ({ target }) => {
      const isTakenFromTheGrip = target !== list;
      if (!isTakenFromTheGrip) this.cancel();
    });
  }

  get isOn(): boolean {
    return this.#lifted !== null;
  }

  cancel() {
    const row = this.#held?.row;
    this.#held = null;
    if (row && this.#lifted) this.#land(row, () => {});
  }

  #press({ target, button, isPrimary, pointerId: pointer, pointerType, clientY: y }: PointerEvent) {
    if (button !== 0 || !isPrimary || !(target instanceof Element)) return;
    const isOnGrip = target.closest(".grip") !== null;
    if (!isOnGrip && (pointerType === "touch" || target.closest("button, a, textarea"))) return;
    const row = target.closest("li");
    if (row && this.#canMove(row)) this.#held = { row, pointer, y };
  }

  #move({ pointerId, buttons, clientY }: PointerEvent) {
    const held = this.#held;
    if (held?.pointer !== pointerId) return;
    if (!buttons) return this.cancel();
    if (!this.#lifted && Math.abs(clientY - held.y) < LIFTS_AFTER_PX) return;
    const lifted = (this.#lifted ??= this.#lift(held));
    this.#scroll(clientY);
    const { rows, tops, heights, from, scrolled } = lifted;
    const last = rows.length - 1;
    const wanted = clientY - held.y + this.#list.scrollTop - scrolled;
    const by = Math.min(Math.max(wanted, tops[0]! - tops[from]!), tops[last]! + heights[last]! - tops[from]! - heights[from]!);
    const top = tops[from]! + by;
    const middle = (at: number) => tops[at]! + heights[at]! / 2;
    lifted.to = from;
    while (lifted.to < last && top + heights[from]! > middle(lifted.to + 1)) lifted.to++;
    while (lifted.to > 0 && lifted.to <= from && top < middle(lifted.to - 1)) lifted.to--;
    rows.forEach((row, at) => {
      const makesRoom = at > from && at <= lifted.to ? -heights[from]! : at < from && at >= lifted.to ? heights[from]! : 0;
      row.style.translate = `0 ${at === from ? by : makesRoom}px`;
    });
  }

  #lift({ row, pointer }: Held): Lifted {
    const rows = [...this.#list.children] as HTMLElement[];
    for (const one of rows) one.classList.remove("slides", "landing");
    this.#list.setPointerCapture(pointer);
    this.#list.classList.add("sorting");
    row.classList.add("lifted");
    const from = rows.indexOf(row);
    const lifted = {
      rows, from, to: from,
      tops: rows.map((one) => one.offsetTop),
      heights: rows.map((one) => one.offsetHeight),
      scrolled: this.#list.scrollTop,
    };
    this.#lifted = lifted;
    this.#changed();
    return lifted;
  }

  #scroll(y: number) {
    const { top, bottom } = this.#list.getBoundingClientRect();
    if (y < top + NEAR_EDGE_PX) this.#list.scrollTop -= SCROLL_STEP_PX;
    if (y > bottom - NEAR_EDGE_PX) this.#list.scrollTop += SCROLL_STEP_PX;
  }

  #release() {
    const row = this.#held?.row;
    this.#held = null;
    if (!row || !this.#lifted) return;
    const { rows, from, to } = this.#lifted;
    const before = rows.filter((one) => one !== row)[to] ?? null;
    this.#land(row, () => from !== to && this.#drop(row, before));
  }

  #land(row: HTMLElement, change: () => void) {
    const { rows } = this.#lifted!;
    this.#lifted = null;
    slide(rows, () => {
      this.#list.classList.remove("sorting");
      row.classList.replace("lifted", "landing");
      change();
    });
    this.#changed();
  }
}
