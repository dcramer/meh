const DEFAULT_LIMIT = 60;
const DEFAULT_WINDOW_MS = 60 * 60 * 1000;
const MAX_TRACKED_KEYS = 10000;

export class RateLimiter {
  constructor({ limit = DEFAULT_LIMIT, windowMs = DEFAULT_WINDOW_MS } = {}) {
    this.limit = limit;
    this.windowMs = windowMs;
    this.hits = new Map();
  }

  peek(key, nowMs = Date.now()) {
    const cutoff = nowMs - this.windowMs;
    const existing = this.hits.get(key);
    const recent = existing ? existing.filter((ts) => ts > cutoff) : [];
    if (recent.length >= this.limit) {
      const retryAfter = Math.max(1, Math.ceil((recent[0] + this.windowMs - nowMs) / 1000));
      return { allowed: false, retryAfter };
    }
    return { allowed: true, remaining: this.limit - recent.length };
  }

  take(key, nowMs = Date.now()) {
    const cutoff = nowMs - this.windowMs;
    if (this.hits.size >= MAX_TRACKED_KEYS) {
      this.prune(cutoff);
    }
    const existing = this.hits.get(key);
    const recent = existing ? existing.filter((ts) => ts > cutoff) : [];
    if (recent.length >= this.limit) {
      this.hits.set(key, recent);
      const retryAfter = Math.max(1, Math.ceil((recent[0] + this.windowMs - nowMs) / 1000));
      return { allowed: false, retryAfter };
    }
    recent.push(nowMs);
    this.hits.set(key, recent);
    return { allowed: true, remaining: this.limit - recent.length };
  }

  prune(cutoff) {
    for (const [key, stamps] of this.hits) {
      const kept = stamps.filter((ts) => ts > cutoff);
      if (kept.length === 0) {
        this.hits.delete(key);
      } else {
        this.hits.set(key, kept);
      }
    }
  }
}
