import type { Event, Summary } from "./proto.ts";

/** The events of one thread, with no gaps. Later ones wait until the gap is filled. */
export class Log {
  readonly events: Event[] = [];
  #waiting = new Map<number, Event>();
  #newest = 0;

  /** Returns whether anything can be shown that couldn't before. */
  add(events: Iterable<Event>, summary?: Summary): boolean {
    const before = this.events.length;
    this.#newest = Math.max(this.#newest, summary?.seq ?? 0);
    for (const event of events) {
      this.#newest = Math.max(this.#newest, event.seq);
      if (event.seq > this.events.length) this.#waiting.set(event.seq, event);
    }
    for (;;) {
      const next = this.#waiting.get(this.events.length + 1);
      if (!next) break;
      this.#waiting.delete(next.seq);
      this.events.push(next);
    }
    return this.events.length > before;
  }

  /** The last event before a gap, or null when nothing is missing. */
  get missingAfter(): number | null {
    return this.#newest > this.events.length ? this.events.length : null;
  }
}
