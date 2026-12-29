export interface StreamVariant {
  id: string;
  label: string;
  width: number;
  height: number;
  bandwidth: number;
  codecs: string;
}

export type VideoVariant = StreamVariant;

export const HEADROOM = 0.8;
export const STEP_UP_HYSTERESIS = 1.3;
export const EWMA_UP = 0.25;
export const EWMA_DOWN = 0.65;
export const START_BANDWIDTH_CAP = 2_000_000;
export const MAX_SAMPLE_BPS = 50_000_000;

let sessionBandwidthBps: number | null = null;

export function resetSessionBandwidth() {
  sessionBandwidthBps = null;
}

export function getSessionBandwidthBps(): number | null {
  return sessionBandwidthBps;
}

export class AbrPicker {
  #ewmaBps: number | null = null;
  #currentIndex: number;
  #manualId: string | null = null;

  constructor(variants: readonly StreamVariant[], initialBandwidthBps?: number | null) {
    const seed =
      sessionBandwidthBps !== null && sessionBandwidthBps > 0
        ? sessionBandwidthBps
        : typeof initialBandwidthBps === "number" && Number.isFinite(initialBandwidthBps) && initialBandwidthBps > 0
          ? Math.min(initialBandwidthBps, MAX_SAMPLE_BPS)
          : null;
    if (seed !== null) {
      this.#ewmaBps = seed;
    }
    this.#currentIndex = initialRungIndex(variants, seed);
  }

  get bandwidthBps(): number | null {
    return this.#ewmaBps;
  }

  get manualId(): string | null {
    return this.#manualId;
  }

  setManual(id: string | null, variants: readonly StreamVariant[]) {
    this.#manualId = id;
    if (id !== null) {
      const idx = variants.findIndex((v) => v.id === id);
      if (idx >= 0) this.#currentIndex = idx;
    }
  }

  record(bytes: number, elapsedMs: number) {
    if (bytes <= 0 || elapsedMs <= 0) return;
    const bps = Math.min((bytes * 8 * 1000) / Math.max(elapsedMs, 1), MAX_SAMPLE_BPS);
    if (this.#ewmaBps === null) {
      this.#ewmaBps = bps;
    } else {
      const alpha = bps < this.#ewmaBps ? EWMA_DOWN : EWMA_UP;
      this.#ewmaBps = alpha * bps + (1 - alpha) * this.#ewmaBps;
    }
    sessionBandwidthBps = this.#ewmaBps;
  }

  pick<T extends StreamVariant>(variants: readonly T[]): T {
    if (this.#manualId !== null) {
      const fixed = variants.find((v) => v.id === this.#manualId);
      if (fixed) return fixed;
    }
    const idx = Math.max(0, Math.min(this.#currentIndex, variants.length - 1));
    if (this.#ewmaBps === null || variants.length <= 1) {
      this.#currentIndex = idx;
      return variants[idx]!;
    }
    const budget = this.#ewmaBps * HEADROOM;
    const current = variants[idx]!;

    if (current.bandwidth > budget) {
      let next = 0;
      for (let i = variants.length - 1; i >= 0; i--) {
        if (variants[i]!.bandwidth <= budget) {
          next = i;
          break;
        }
      }
      this.#currentIndex = next;
      return variants[next]!;
    }

    let best = idx;
    for (let i = idx + 1; i < variants.length; i++) {
      if (variants[i]!.bandwidth * STEP_UP_HYSTERESIS <= budget) best = i;
    }
    this.#currentIndex = best;
    return variants[best]!;
  }
}

export function initialRungIndex(variants: readonly StreamVariant[], estimatedBps?: number | null): number {
  if (variants.length <= 1) return 0;
  const cap =
    typeof estimatedBps === "number" && Number.isFinite(estimatedBps) && estimatedBps > 0
      ? estimatedBps * HEADROOM
      : START_BANDWIDTH_CAP;
  let picked = 0;
  for (let i = 0; i < variants.length; i++) {
    if (variants[i]!.bandwidth <= cap) picked = i;
  }
  return picked;
}

export function formatDuration(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return "";
  const total = Math.round(seconds);
  const hrs = Math.floor(total / 3600);
  const mins = Math.floor((total % 3600) / 60);
  const secs = total % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return hrs > 0 ? `${hrs}:${pad(mins)}:${pad(secs)}` : `${mins}:${pad(secs)}`;
}
