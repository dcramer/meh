import type { Event, Summary } from "./proto.ts";

const lastOf = (event: Event) => (event.kind === "skipped" ? event.last : event.seq);

export class Log {
  readonly events: Event[];
  #waiting = new Map<number, Event>();
  #newest = 0;

  constructor(events: Event[] = []) {
    this.events = [...events];
  }

  get first(): number {
    return this.events[0]?.seq ?? 1;
  }

  get #end(): number {
    const last = this.events.at(-1);
    return last ? lastOf(last) : 0;
  }

  at(seq: number): Event | null {
    const event = this.events[this.#from(seq)];
    return event && event.seq <= seq ? event : null;
  }

  add(events: Iterable<Event>, summary?: Summary): Event[] {
    const added: Event[] = [];
    this.#newest = Math.max(this.#newest, summary?.seq ?? 0);
    for (const event of events) {
      this.#newest = Math.max(this.#newest, lastOf(event));
      if (event.seq > this.#end) this.#waiting.set(event.seq, event);
    }
    for (;;) {
      const next = this.#waiting.get(this.#end + 1);
      if (!next) break;
      this.#waiting.delete(next.seq);
      this.events.push(next);
      added.push(next);
    }
    return added;
  }

  put(events: Event[]): boolean {
    const known = events.filter((event) => lastOf(event) <= this.#end);
    const from = known[0]?.seq;
    if (from === undefined || !this.events.length) return false;
    const to = lastOf(known.at(-1)!);
    if (to < this.first - 1) return false;
    const at = this.#from(from);
    this.events.splice(at, this.#from(to + 1) - at, ...known);
    return true;
  }

  get missingAfter(): number | null {
    return this.#newest > this.#end ? this.#end : null;
  }

  #from(seq: number): number {
    let low = 0;
    let high = this.events.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (lastOf(this.events[middle]!) >= seq) high = middle;
      else low = middle + 1;
    }
    return low;
  }
}
