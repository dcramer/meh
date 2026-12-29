export interface VideoVariant {
  id: string;
  label: string;
  width: number;
  height: number;
  bandwidth: number;
  codecs: string;
}

export interface VideoInfo {
  mode: "hls" | "range";
  duration: number;
  width: number;
  height: number;
  has_audio: boolean;
  segment_duration: number;
  segments: number;
  variants: VideoVariant[];
  size: number;
  mime: string;
}

export interface VideoCallbacks {
  onQuality?(active: VideoVariant, isAuto: boolean): void;
  onCleared?(): void;
  onError?(message: string): void;
}

const SAFETY_FACTOR = 0.8;
const STEP_UP_HYSTERESIS = 1.3;
const EWMA_UP = 0.25;
const EWMA_DOWN = 0.65;
const START_BANDWIDTH_CAP = 2_000_000;
const BUFFER_AHEAD_SECS = 12;
const BUFFER_BEHIND_SECS = 30;
const CLEARED_STATUS = 410;

export class AbrPicker {
  #ewmaBps: number | null = null;
  #currentIndex: number;
  #manualId: string | null = null;

  constructor(variants: readonly VideoVariant[]) {
    this.#currentIndex = initialRungIndex(variants);
  }

  get bandwidthBps(): number | null {
    return this.#ewmaBps;
  }

  get manualId(): string | null {
    return this.#manualId;
  }

  setManual(id: string | null, variants: readonly VideoVariant[]) {
    this.#manualId = id;
    if (id !== null) {
      const idx = variants.findIndex((v) => v.id === id);
      if (idx >= 0) this.#currentIndex = idx;
    }
  }

  record(bytes: number, elapsedMs: number) {
    if (bytes <= 0 || elapsedMs <= 0) return;
    const bps = (bytes * 8 * 1000) / Math.max(elapsedMs, 1);
    if (this.#ewmaBps === null) {
      this.#ewmaBps = bps;
    } else {
      const alpha = bps < this.#ewmaBps ? EWMA_DOWN : EWMA_UP;
      this.#ewmaBps = alpha * bps + (1 - alpha) * this.#ewmaBps;
    }
  }

  pick(variants: readonly VideoVariant[]): VideoVariant {
    if (this.#manualId !== null) {
      const fixed = variants.find((v) => v.id === this.#manualId);
      if (fixed) return fixed;
    }
    const idx = Math.max(0, Math.min(this.#currentIndex, variants.length - 1));
    if (this.#ewmaBps === null || variants.length <= 1) {
      this.#currentIndex = idx;
      return variants[idx]!;
    }
    const budget = this.#ewmaBps * SAFETY_FACTOR;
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

export function initialRungIndex(variants: readonly VideoVariant[]): number {
  if (variants.length <= 1) return 0;
  let picked = 0;
  for (let i = 0; i < variants.length; i++) {
    if (variants[i]!.bandwidth <= START_BANDWIDTH_CAP) picked = i;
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

function xhrBytes(url: string, signal?: AbortSignal): Promise<{ status: number; buffer: ArrayBuffer | null }> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) return reject(new DOMException("Aborted", "AbortError"));
    const xhr = new XMLHttpRequest();
    const onAbort = () => {
      xhr.abort();
      reject(new DOMException("Aborted", "AbortError"));
    };
    signal?.addEventListener("abort", onAbort, { once: true });
    xhr.open("GET", url);
    xhr.responseType = "arraybuffer";
    xhr.onload = () => {
      signal?.removeEventListener("abort", onAbort);
      resolve({ status: xhr.status, buffer: xhr.status >= 200 && xhr.status < 300 ? (xhr.response as ArrayBuffer) : null });
    };
    xhr.onerror = () => {
      signal?.removeEventListener("abort", onAbort);
      resolve({ status: 0, buffer: null });
    };
    xhr.onabort = () => {
      signal?.removeEventListener("abort", onAbort);
      reject(new DOMException("Aborted", "AbortError"));
    };
    xhr.send();
  });
}

export async function fetchVideoInfo(baseUrl: string, signal?: AbortSignal): Promise<{ status: number; info: VideoInfo | null }> {
  try {
    const { status, buffer } = await xhrBytes(`${baseUrl}/info.json`, signal);
    if (!buffer) return { status, info: null };
    const text = new TextDecoder().decode(buffer);
    return { status, info: JSON.parse(text) as VideoInfo };
  } catch {
    return { status: 0, info: null };
  }
}

type ManagedMediaSourceCtor = typeof MediaSource;

function getMediaSourceCtor(): { ctor: ManagedMediaSourceCtor; isManaged: boolean } | null {
  const g = globalThis as unknown as {
    MediaSource?: ManagedMediaSourceCtor;
    ManagedMediaSource?: ManagedMediaSourceCtor;
  };
  if (g.MediaSource) return { ctor: g.MediaSource, isManaged: false };
  if (g.ManagedMediaSource) return { ctor: g.ManagedMediaSource, isManaged: true };
  return null;
}

export class VideoStream {
  readonly #video: HTMLVideoElement;
  readonly #baseUrl: string;
  readonly #directUrl: string;
  readonly #info: VideoInfo | null;
  readonly #callbacks: VideoCallbacks;
  readonly #initCache = new Map<string, ArrayBuffer>();
  readonly #loaded = new Set<number>();

  #supportedVariants: VideoVariant[] = [];
  #picker: AbrPicker;
  #ms: MediaSource | null = null;
  #sb: SourceBuffer | null = null;
  #objectUrl: string | null = null;
  #appendedInit: string | null = null;
  #activeCodecMime: string | null = null;
  #nextSegment = 0;
  #loading = false;
  #abort: AbortController | null = null;
  #destroyed = false;
  #generation = 0;
  #mode: "mse" | "native-hls" | "range" = "range";
  #disconnectWatch: MutationObserver | null = null;

  constructor(
    video: HTMLVideoElement,
    baseUrl: string,
    directUrl: string,
    info: VideoInfo | null,
    callbacks: VideoCallbacks = {},
  ) {
    this.#video = video;
    this.#baseUrl = baseUrl;
    this.#directUrl = directUrl;
    this.#info = info;
    this.#supportedVariants = info?.variants ? [...info.variants] : [];
    this.#callbacks = callbacks;
    this.#picker = new AbrPicker(this.#supportedVariants);
  }

  get mode(): "mse" | "native-hls" | "range" {
    return this.#mode;
  }

  get variants(): readonly VideoVariant[] {
    return this.#supportedVariants;
  }

  start() {
    if (this.#destroyed) return;
    this.#watchDisconnect();
    const info = this.#info;
    if (info && info.mode === "hls" && info.variants.length > 0 && info.segments > 0) {
      if (this.#tryStartMse(info)) return;
      if (this.#video.canPlayType("application/vnd.apple.mpegurl")) {
        this.#mode = "native-hls";
        this.#video.src = `${this.#baseUrl}/master.m3u8`;
        return;
      }
    }
    this.#startRange();
  }

  setQuality(id: string | null) {
    if (this.#destroyed || this.#mode !== "mse" || !this.#info) return;
    this.#picker.setManual(id, this.#supportedVariants);
    const chosen = this.#picker.pick(this.#supportedVariants);
    this.#callbacks.onQuality?.(chosen, id === null);
    this.#rebufferFrom(this.#video.currentTime, true);
  }

  retryFromCurrentTime() {
    if (this.#destroyed) return;
    if (this.#mode === "mse" && this.#ms && this.#ms.readyState !== "closed") {
      this.#rebufferFrom(this.#video.currentTime, false);
      return;
    }
    const at = this.#video.currentTime;
    const src = this.#video.src;
    if (src) {
      this.#video.load();
      if (at > 0) {
        this.#video.addEventListener(
          "loadedmetadata",
          () => {
            if (!this.#destroyed) this.#video.currentTime = at;
          },
          { once: true },
        );
      }
      void this.#video.play().catch(() => {});
    }
  }

  destroy() {
    if (this.#destroyed) return;
    this.#destroyed = true;
    this.#generation++;
    this.#abort?.abort();
    this.#abort = null;
    this.#disconnectWatch?.disconnect();
    this.#disconnectWatch = null;
    this.#video.removeEventListener("timeupdate", this.#onTimeUpdate);
    this.#video.removeEventListener("seeking", this.#onSeeking);
    if (this.#objectUrl) {
      URL.revokeObjectURL(this.#objectUrl);
      this.#objectUrl = null;
    }
    this.#ms = null;
    this.#sb = null;
    this.#video.removeAttribute("src");
    this.#video.load();
  }

  #watchDisconnect() {
    if (this.#disconnectWatch || typeof MutationObserver === "undefined" || !document.body) return;
    const watch = new MutationObserver(() => {
      if (!this.#video.isConnected) this.destroy();
    });
    watch.observe(document.body, { childList: true, subtree: true });
    this.#disconnectWatch = watch;
  }

  #startRange() {
    this.#mode = "range";
    this.#video.src = this.#directUrl;
  }

  #tryStartMse(info: VideoInfo): boolean {
    const found = getMediaSourceCtor();
    if (!found) return false;
    const supported = info.variants.filter((v) => found.ctor.isTypeSupported(`video/mp4; codecs="${v.codecs}"`));
    if (supported.length === 0) return false;
    this.#supportedVariants = supported;
    this.#picker = new AbrPicker(supported);

    const first = this.#picker.pick(supported);
    const mime = `video/mp4; codecs="${first.codecs}"`;

    this.#mode = "mse";
    if (found.isManaged) this.#video.disableRemotePlayback = true;
    const ms = new found.ctor();
    this.#ms = ms;
    this.#objectUrl = URL.createObjectURL(ms);
    this.#video.src = this.#objectUrl;

    ms.addEventListener(
      "sourceopen",
      () => {
        if (this.#destroyed || this.#ms !== ms) return;
        try {
          if (Number.isFinite(info.duration) && info.duration > 0) {
            ms.duration = info.duration;
          }
          this.#sb = ms.addSourceBuffer(mime);
          this.#activeCodecMime = mime;
        } catch {
          this.#fallbackFromMse();
          return;
        }
        this.#video.addEventListener("timeupdate", this.#onTimeUpdate);
        this.#video.addEventListener("seeking", this.#onSeeking);
        this.#callbacks.onQuality?.(first, this.#picker.manualId === null);
        void this.#pump();
      },
      { once: true },
    );
    return true;
  }

  #fallbackFromMse() {
    if (this.#destroyed) return;
    this.#abort?.abort();
    this.#video.removeEventListener("timeupdate", this.#onTimeUpdate);
    this.#video.removeEventListener("seeking", this.#onSeeking);
    if (this.#objectUrl) {
      URL.revokeObjectURL(this.#objectUrl);
      this.#objectUrl = null;
    }
    this.#ms = null;
    this.#sb = null;
    if (this.#video.canPlayType("application/vnd.apple.mpegurl")) {
      this.#mode = "native-hls";
      this.#video.src = `${this.#baseUrl}/master.m3u8`;
    } else {
      this.#startRange();
    }
  }

  #onTimeUpdate = () => {
    if (this.#destroyed || this.#mode !== "mse") return;
    if (!this.#video.isConnected) return this.destroy();
    void this.#pump();
  };

  #onSeeking = () => {
    if (this.#destroyed || this.#mode !== "mse") return;
    if (!this.#video.isConnected) return this.destroy();
    this.#rebufferFrom(this.#video.currentTime, false);
  };

  #rebufferFrom(timeSec: number, dropFuture: boolean) {
    const info = this.#info;
    if (!info) return;
    const segDur = Math.max(info.segment_duration, 0.5);
    const target = Math.max(0, Math.min(info.segments - 1, Math.floor(timeSec / segDur)));
    this.#generation++;
    this.#abort?.abort();
    this.#abort = null;
    this.#loading = false;
    for (const seg of [...this.#loaded]) {
      if (seg >= target && (dropFuture || !this.#isBuffered(timeSec))) {
        this.#loaded.delete(seg);
      }
    }
    this.#nextSegment = target;
    void this.#pump(dropFuture ? Math.max(0, timeSec + 0.5) : null);
  }

  #isBuffered(timeSec: number): boolean {
    const sb = this.#sb;
    if (!sb) return false;
    const ranges = sb.buffered;
    for (let i = 0; i < ranges.length; i++) {
      if (timeSec >= ranges.start(i) - 0.1 && timeSec <= ranges.end(i) + 0.1) return true;
    }
    return false;
  }

  #bufferedAhead(): number {
    const sb = this.#sb;
    if (!sb) return 0;
    const now = this.#video.currentTime;
    const ranges = sb.buffered;
    for (let i = 0; i < ranges.length; i++) {
      if (now >= ranges.start(i) - 0.25 && now <= ranges.end(i) + 0.25) {
        return Math.max(0, ranges.end(i) - now);
      }
    }
    return 0;
  }

  #isClosed(): boolean {
    return !this.#ms || this.#ms.readyState === "closed";
  }

  async #pump(clearAfterSec: number | null = null) {
    if (this.#destroyed || this.#loading || !this.#info || !this.#sb || this.#isClosed()) return;
    if (!this.#video.isConnected) return this.destroy();
    const info = this.#info;
    const gen = this.#generation;

    if (clearAfterSec !== null) {
      await this.#removeRange(clearAfterSec, Math.max(info.duration + 1, clearAfterSec + 1), gen);
      if (this.#destroyed || gen !== this.#generation) return;
    }

    while (!this.#destroyed && gen === this.#generation) {
      while (this.#nextSegment < info.segments && this.#loaded.has(this.#nextSegment)) {
        this.#nextSegment++;
      }
      if (this.#nextSegment >= info.segments) {
        if (this.#ms?.readyState === "open" && !this.#sb?.updating) {
          try {
            this.#ms.endOfStream();
          } catch {}
        }
        return;
      }
      if (this.#loaded.size > 0 && this.#bufferedAhead() >= BUFFER_AHEAD_SECS) return;

      this.#loading = true;
      const controller = new AbortController();
      this.#abort = controller;
      const segIndex = this.#nextSegment;
      const variant = this.#picker.pick(this.#supportedVariants);
      this.#callbacks.onQuality?.(variant, this.#picker.manualId === null);

      try {
        await this.#evictOld(gen);
        if (this.#destroyed || gen !== this.#generation) return;

        if (this.#appendedInit !== variant.id) {
          const nextMime = `video/mp4; codecs="${variant.codecs}"`;
          if (this.#activeCodecMime !== nextMime && this.#sb && typeof this.#sb.changeType === "function") {
            if (this.#sb.updating) await waitUpdateEnd(this.#sb);
            if (this.#destroyed || gen !== this.#generation || this.#isClosed()) return;
            try {
              this.#sb.changeType(nextMime);
              this.#activeCodecMime = nextMime;
            } catch {}
          }
          let initBuf = this.#initCache.get(variant.id);
          if (!initBuf) {
            const res = await xhrBytes(`${this.#baseUrl}/v/${variant.id}/init.mp4`, controller.signal);
            if (res.status === CLEARED_STATUS) {
              this.#callbacks.onCleared?.();
              return;
            }
            if (!res.buffer) throw new Error(`init.mp4 failed (${res.status})`);
            initBuf = res.buffer;
            this.#initCache.set(variant.id, initBuf);
          }
          if (this.#destroyed || gen !== this.#generation) return;
          await this.#appendBuffer(initBuf, gen);
          if (this.#destroyed || gen !== this.#generation) return;
          this.#appendedInit = variant.id;
        }

        const t0 = performance.now();
        const segRes = await xhrBytes(`${this.#baseUrl}/v/${variant.id}/seg-${segIndex}.m4s`, controller.signal);
        if (segRes.status === CLEARED_STATUS) {
          this.#callbacks.onCleared?.();
          return;
        }
        if (!segRes.buffer) throw new Error(`segment ${segIndex} failed (${segRes.status})`);
        const segBuf = segRes.buffer;
        const elapsed = performance.now() - t0;
        if (this.#destroyed || gen !== this.#generation) return;

        this.#picker.record(segBuf.byteLength, elapsed);
        await this.#appendBuffer(segBuf, gen);
        if (this.#destroyed || gen !== this.#generation) return;

        this.#loaded.add(segIndex);
        this.#nextSegment = segIndex + 1;
      } catch (err) {
        if (controller.signal.aborted || this.#destroyed || gen !== this.#generation) return;
        if (this.#loaded.size === 0) {
          this.#fallbackFromMse();
          return;
        }
        this.#callbacks.onError?.(err instanceof Error ? err.message : "Couldn't load video segment");
        return;
      } finally {
        if (this.#abort === controller) this.#abort = null;
        if (gen === this.#generation) this.#loading = false;
      }
    }
  }

  async #appendBuffer(buf: ArrayBuffer, gen: number): Promise<void> {
    const sb = this.#sb;
    if (!sb || this.#isClosed() || this.#destroyed || gen !== this.#generation) return;
    if (sb.updating) await waitUpdateEnd(sb);
    if (this.#destroyed || gen !== this.#generation || this.#isClosed()) return;
    sb.appendBuffer(buf);
    await waitUpdateEnd(sb);
  }

  async #removeRange(start: number, end: number, gen: number): Promise<void> {
    const sb = this.#sb;
    if (!sb || this.#isClosed() || this.#destroyed || gen !== this.#generation || end <= start) return;
    if (sb.updating) await waitUpdateEnd(sb);
    if (this.#destroyed || gen !== this.#generation || this.#isClosed()) return;
    try {
      sb.remove(start, end);
      await waitUpdateEnd(sb);
    } catch {}
  }

  async #evictOld(gen: number): Promise<void> {
    const sb = this.#sb;
    if (!sb || this.#isClosed() || this.#destroyed || gen !== this.#generation) return;
    const cutoff = this.#video.currentTime - BUFFER_BEHIND_SECS;
    if (cutoff <= 0 || sb.buffered.length === 0) return;
    const firstStart = sb.buffered.start(0);
    if (firstStart >= cutoff) return;
    await this.#removeRange(firstStart, cutoff, gen);
    if (this.#destroyed || gen !== this.#generation) return;
    const segDur = Math.max(this.#info?.segment_duration ?? 4, 0.5);
    const evictedBefore = Math.floor(cutoff / segDur);
    for (const seg of [...this.#loaded]) {
      if (seg < evictedBefore) this.#loaded.delete(seg);
    }
  }
}

function waitUpdateEnd(sb: SourceBuffer): Promise<void> {
  return new Promise((resolve) => {
    const done = () => {
      sb.removeEventListener("updateend", done);
      sb.removeEventListener("error", done);
      resolve();
    };
    sb.addEventListener("updateend", done, { once: true });
    sb.addEventListener("error", done, { once: true });
  });
}
