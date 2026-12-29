import type { Step, Widget } from "./proto.ts";

export type WholeStep = { readonly step: Step; readonly widget?: Widget };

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

export class WholeSteps extends Asks<WholeStep> {
  #here = new Map<number, WholeStep>();

  get(seq: number): WholeStep | undefined {
    return this.#here.get(seq);
  }

  override came(seq: number, whole: WholeStep | null) {
    if (whole) this.#here.set(seq, whole);
    super.came(seq, whole);
  }

  override clear() {
    super.clear();
    this.#here.clear();
  }
}
