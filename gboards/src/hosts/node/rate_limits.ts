import { CALLS_A_MINUTE, type Limit } from "../../host.ts";

const MINUTE = 60_000;
const MOST_KEPT = 100_000;

export class RateLimits {
  private readonly counts = new Map<string, number>();
  private since = 0;

  constructor(private readonly most: Record<Limit, number> = CALLS_A_MINUTE) {}

  isWithin(limit: Limit, caller: string): boolean {
    const now = Date.now();
    if (now - this.since >= MINUTE) {
      this.counts.clear();
      this.since = now;
    }
    const key = `${limit} ${caller}`;
    const count = (this.counts.get(key) ?? 0) + 1;
    if (count === 1 && this.counts.size >= MOST_KEPT) return false;
    this.counts.set(key, count);
    return count <= this.most[limit];
  }
}
