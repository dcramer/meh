import { CALLS_A_MINUTE, type Limit } from "../../host.ts";

const MINUTE = 60_000;
const MOST_KEPT = 100_000;

export class RateLimits {
  private readonly counts = new Map<Limit, Map<string, number>>();
  private since = 0;

  constructor(private readonly most: Record<Limit, number> = CALLS_A_MINUTE) {}

  isWithin(limit: Limit, caller: string): boolean {
    const now = Date.now();
    if (now - this.since >= MINUTE) {
      this.counts.clear();
      this.since = now;
    }
    const counts = this.counts.get(limit) ?? new Map<string, number>();
    this.counts.set(limit, counts);
    const count = (counts.get(caller) ?? 0) + 1;
    if (count === 1 && counts.size >= MOST_KEPT) return false;
    counts.set(caller, count);
    return count <= this.most[limit];
  }
}
