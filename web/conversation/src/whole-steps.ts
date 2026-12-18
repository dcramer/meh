import type { Step } from "./proto.ts";

type Hear = (step: Step | null) => void;

export class WholeSteps {
  #ask: (seq: number) => void;
  #here = new Map<number, Step>();
  #waiting = new Map<number, Hear[]>();

  constructor(ask: (seq: number) => void) {
    this.#ask = ask;
  }

  get(seq: number): Step | undefined {
    return this.#here.get(seq);
  }

  bring(seq: number, hear: Hear) {
    const others = this.#waiting.get(seq);
    if (others) return void others.push(hear);
    this.#waiting.set(seq, [hear]);
    this.#ask(seq);
  }

  came(seq: number, step: Step | null) {
    const waiting = this.#waiting.get(seq);
    if (!waiting) return;
    this.#waiting.delete(seq);
    if (step) this.#here.set(seq, step);
    for (const hear of waiting) hear(step);
  }

  clear() {
    this.#here.clear();
    this.#waiting.clear();
  }
}
