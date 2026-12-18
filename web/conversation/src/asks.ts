import type { Step } from "./proto.ts";

type Hear<T> = (came: T | null) => void;

export class Asks<T> {
  #ask: (seq: number) => void;
  #waiting = new Map<number, Hear<T>[]>();

  constructor(ask: (seq: number) => void) {
    this.#ask = ask;
  }

  bring(seq: number, hear: Hear<T>) {
    const others = this.#waiting.get(seq);
    if (others) return void others.push(hear);
    this.#waiting.set(seq, [hear]);
    this.#ask(seq);
  }

  came(seq: number, what: T | null) {
    const waiting = this.#waiting.get(seq);
    this.#waiting.delete(seq);
    for (const hear of waiting ?? []) hear(what);
  }

  clear() {
    this.#waiting.clear();
  }
}

export class WholeSteps extends Asks<Step> {
  #here = new Map<number, Step>();

  get(seq: number): Step | undefined {
    return this.#here.get(seq);
  }

  override came(seq: number, step: Step | null) {
    if (step) this.#here.set(seq, step);
    super.came(seq, step);
  }

  override clear() {
    super.clear();
    this.#here.clear();
  }
}
