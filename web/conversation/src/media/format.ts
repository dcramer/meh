export const PLAYBACK_RATES = [1, 1.25, 1.5, 2, 0.75] as const;

export function nextPlaybackRate(current: number): number {
  const idx = PLAYBACK_RATES.findIndex((rate) => Math.abs(rate - current) < 0.01);
  return PLAYBACK_RATES[(idx + 1) % PLAYBACK_RATES.length]!;
}

export function formatRate(rate: number): string {
  return `${rate}×`;
}

export function formatDuration(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return "";
  return formatTimestamp(seconds);
}

export function formatTimestamp(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return "0:00";
  const total = Math.round(seconds);
  const hrs = Math.floor(total / 3600);
  const mins = Math.floor((total % 3600) / 60);
  const secs = total % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return hrs > 0 ? `${hrs}:${pad(mins)}:${pad(secs)}` : `${mins}:${pad(secs)}`;
}

const MIME_LABELS: Record<string, string> = {
  mpeg: "MP3",
  mp4: "M4A",
  "x-m4a": "M4A",
  aac: "AAC",
  ogg: "OGG",
  wav: "WAV",
  "x-wav": "WAV",
  flac: "FLAC",
  "x-flac": "FLAC",
  webm: "WEBM",
};

export function formatAudioType(mime: string): string {
  const raw = mime.split(";")[0]?.trim().toLowerCase() ?? "";
  const subtype = raw.includes("/") ? raw.split("/")[1]! : raw;
  if (!subtype) return "";
  return MIME_LABELS[subtype] ?? subtype.replace(/^x-/, "").toUpperCase();
}

const disconnectCallbacks = new Map<Node, () => void>();
let disconnectObserver: MutationObserver | null = null;

function ensureObserver() {
  if (disconnectObserver || typeof MutationObserver === "undefined" || !document.body) return;
  disconnectObserver = new MutationObserver(() => {
    for (const [node, cb] of [...disconnectCallbacks]) {
      if (!node.isConnected) {
        disconnectCallbacks.delete(node);
        cb();
      }
    }
    if (disconnectCallbacks.size === 0 && disconnectObserver) {
      disconnectObserver.disconnect();
      disconnectObserver = null;
    }
  });
  disconnectObserver.observe(document.body, { childList: true, subtree: true });
}

export function watchDisconnect(node: Node, onGone: () => void): () => void {
  disconnectCallbacks.set(node, onGone);
  ensureObserver();
  return () => {
    disconnectCallbacks.delete(node);
    if (disconnectCallbacks.size === 0 && disconnectObserver) {
      disconnectObserver.disconnect();
      disconnectObserver = null;
    }
  };
}
