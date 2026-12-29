import { el, icon, setIcon } from "../dom.ts";
import { bytes as formatBytes } from "../formatters.ts";
import { whenSeen } from "../image-loader.ts";
import { formatAudioType, formatDuration, formatRate, formatTimestamp, nextPlaybackRate, watchDisconnect } from "../media/format.ts";
import { probeMediaStatus } from "../media/stream.ts";
import { address, drawNotNow, isCleared, redraw, wasCleared } from "../media-store.ts";
import type { Block } from "../proto.ts";
import type { Component, Files } from "./component.ts";

type SoundBlock = Files | Extract<Block, { type: "audio" }>;

const CLEARED = 410;
const SEEK_STEPS = 1000;

function audioSubtitle(block: SoundBlock): string {
  const parts: string[] = [];
  const label = formatAudioType(block.mime);
  if (label) parts.push(label);
  if ("blob" in block.data && block.data.blob.bytes > 0) {
    parts.push(formatBytes(block.data.blob.bytes));
  }
  return parts.join(" · ");
}

function renderAudio(block: SoundBlock, name: string, isWhole: boolean, line: HTMLElement | undefined, cleared: () => void): HTMLElement {
  const from = address(block.mime, block.data, block.mark);
  const isBlob = "blob" in block.data;

  const audio = el("audio");
  audio.preload = "none";

  const playBtn = el("button", { class: "audio-play", label: `Play ${name}` }, icon("play"));

  const bufferedBar = el("span", { class: "audio-buffered" });
  const playedBar = el("span", { class: "audio-played" });
  const slider = el("input", { class: "audio-seek", label: `Seek ${name}` });
  slider.type = "range";
  slider.min = "0";
  slider.max = String(SEEK_STEPS);
  slider.step = "1";
  slider.value = "0";
  slider.disabled = true;
  slider.setAttribute("aria-valuetext", "0:00");

  const track = el("div", { class: "audio-track" }, el("div", { class: "audio-rail" }, bufferedBar, playedBar), slider);
  const time = el("span", { class: "audio-time" }, "0:00");
  const rateBtn = el("button", { class: "audio-rate", label: `Playback speed ${formatRate(1)}` }, formatRate(1));
  const muteBtn = el("button", { class: "icon-button audio-mute", label: "Mute" }, icon("volume"));

  const controls = el("div", { class: "audio-bar" }, playBtn, track, time, rateBtn, muteBtn);
  const statusHost = line ?? el("span", { class: "audio-status" });

  let root: HTMLElement;
  if (isWhole) {
    const sub = audioSubtitle(block);
    const meta = el("div", { class: "audio-head" }, el("span", { class: "audio-emblem" }, icon("audio")), el("div", { class: "audio-title" }, el("div", { class: "audio-name" }, name), sub && el("div", { class: "audio-sub" }, sub)));
    const panel = el("div", { class: "audio-panel" }, meta, controls, el("div", { class: "audio-foot" }, statusHost));
    root = el("div", { class: "whole whole-audio", label: name }, audio, panel);
  } else {
    root = el("div", { class: "preview audio-card" }, audio, controls);
  }

  let attached = false;
  let scrubbing = false;
  let destroyed = false;
  let hasError = false;
  let pendingSeek: number | null = null;
  let probeAbort: AbortController | null = null;
  let unwatchDisconnect: (() => void) | null = null;

  const cleanup = () => {
    if (destroyed) return;
    destroyed = true;
    probeAbort?.abort();
    probeAbort = null;
    unwatchDisconnect?.();
    unwatchDisconnect = null;
    audio.pause();
    audio.removeAttribute("src");
    audio.load();
  };

  const ensureDisconnectWatch = () => {
    if (unwatchDisconnect || destroyed) return;
    queueMicrotask(() => {
      if (destroyed || unwatchDisconnect) return;
      if (!root.isConnected) return cleanup();
      unwatchDisconnect = watchDisconnect(root, cleanup);
    });
  };

  const attachSource = () => {
    if (attached || destroyed) return;
    if (isBlob && isCleared(from)) {
      cleanup();
      redraw(cleared);
      return;
    }
    attached = true;
    audio.preload = "metadata";
    audio.src = from;
  };

  const updateBuffered = (current: number, duration: number) => {
    if (duration <= 0 || audio.buffered.length === 0) {
      bufferedBar.style.left = "0%";
      bufferedBar.style.width = "0%";
      return;
    }
    let start = audio.buffered.start(0);
    let end = audio.buffered.end(0);
    for (let i = 0; i < audio.buffered.length; i++) {
      const s = audio.buffered.start(i);
      const e = audio.buffered.end(i);
      if (current >= s - 0.25 && current <= e + 0.25) {
        start = s;
        end = e;
        break;
      }
      if (e > end) {
        start = s;
        end = e;
      }
    }
    const leftPct = Math.min(100, Math.max(0, (start / duration) * 100));
    const widthPct = Math.min(100 - leftPct, Math.max(0, ((end - start) / duration) * 100));
    bufferedBar.style.left = `${leftPct.toFixed(2)}%`;
    bufferedBar.style.width = `${widthPct.toFixed(2)}%`;
  };

  const updateProgress = () => {
    const duration = Number.isFinite(audio.duration) && audio.duration > 0 ? audio.duration : 0;
    const current = Number.isFinite(audio.currentTime) && audio.currentTime > 0 ? audio.currentTime : 0;
    const totalLabel = formatDuration(duration);
    const currentLabel = formatTimestamp(current);
    time.textContent = totalLabel ? `${currentLabel} / ${totalLabel}` : currentLabel;
    slider.disabled = duration <= 0;
    if (!scrubbing) {
      const ratio = duration > 0 ? Math.min(1, Math.max(0, current / duration)) : 0;
      slider.value = String(Math.round(ratio * SEEK_STEPS));
      slider.setAttribute("aria-valuetext", totalLabel ? `${currentLabel} of ${totalLabel}` : currentLabel);
      playedBar.style.width = `${(ratio * 100).toFixed(2)}%`;
    }
    updateBuffered(current, duration);
  };

  const syncPlayButton = () => {
    const playing = !audio.paused && !audio.ended;
    setIcon(playBtn, playing ? "paused" : "play");
    playBtn.setAttribute("aria-label", `${playing ? "Pause" : "Play"} ${name}`);
    playBtn.classList.toggle("is-playing", playing);
  };

  const retryPlayback = (autoplay: boolean) => {
    if (destroyed) return;
    if (Number.isFinite(audio.currentTime) && audio.currentTime > 0) {
      pendingSeek = audio.currentTime;
    }
    hasError = false;
    statusHost.replaceChildren(el("span", { class: "audio-note" }, "Loading…"));
    audio.src = from;
    audio.load();
    audio.playbackRate = audio.defaultPlaybackRate;
    if (autoplay) {
      ensureDisconnectWatch();
      void audio.play().catch(() => {
        if (!destroyed && !audio.error) statusHost.replaceChildren();
      });
    }
  };

  const showRetry = () => {
    hasError = true;
    statusHost.replaceChildren(...drawNotNow(() => retryPlayback(true)));
  };

  playBtn.addEventListener("click", () => {
    if (destroyed) return;
    attachSource();
    if (destroyed) return;
    if (audio.paused || audio.ended) {
      hasError = false;
      ensureDisconnectWatch();
      statusHost.replaceChildren(el("span", { class: "audio-note" }, "Loading…"));
      void audio.play().catch(() => {
        if (!destroyed && !audio.error) statusHost.replaceChildren();
      });
    } else {
      audio.pause();
    }
  });

  slider.addEventListener("input", () => {
    scrubbing = true;
    const ratio = Number(slider.value) / SEEK_STEPS;
    playedBar.style.width = `${(ratio * 100).toFixed(2)}%`;
    const duration = Number.isFinite(audio.duration) && audio.duration > 0 ? audio.duration : 0;
    if (duration > 0) {
      const target = formatTimestamp(ratio * duration);
      const total = formatDuration(duration);
      time.textContent = `${target} / ${total}`;
      slider.setAttribute("aria-valuetext", `${target} of ${total}`);
    }
  });

  const commitSeek = () => {
    if (!scrubbing) return;
    scrubbing = false;
    const duration = Number.isFinite(audio.duration) && audio.duration > 0 ? audio.duration : 0;
    if (duration > 0) {
      audio.currentTime = (Number(slider.value) / SEEK_STEPS) * duration;
    }
    updateProgress();
  };

  slider.addEventListener("change", commitSeek);
  slider.addEventListener("pointerup", commitSeek);

  rateBtn.addEventListener("click", () => {
    const next = nextPlaybackRate(audio.playbackRate);
    audio.defaultPlaybackRate = next;
    audio.playbackRate = next;
    const label = formatRate(next);
    rateBtn.textContent = label;
    rateBtn.setAttribute("aria-label", `Playback speed ${label}`);
  });

  muteBtn.addEventListener("click", () => {
    audio.muted = !audio.muted;
    setIcon(muteBtn, audio.muted ? "muted" : "volume");
    muteBtn.setAttribute("aria-label", audio.muted ? "Unmute" : "Mute");
    muteBtn.title = audio.muted ? "Unmute" : "Mute";
  });

  audio.addEventListener("loadedmetadata", () => {
    hasError = false;
    statusHost.replaceChildren();
    if (pendingSeek !== null && pendingSeek > 0 && Number.isFinite(audio.duration) && audio.duration > 0) {
      audio.currentTime = Math.min(pendingSeek, audio.duration);
    }
    pendingSeek = null;
    audio.playbackRate = audio.defaultPlaybackRate;
    updateProgress();
  });
  audio.addEventListener("durationchange", updateProgress);
  audio.addEventListener("timeupdate", updateProgress);
  audio.addEventListener("progress", updateProgress);
  audio.addEventListener("playing", () => {
    hasError = false;
    statusHost.replaceChildren();
    syncPlayButton();
  });
  audio.addEventListener("play", () => {
    ensureDisconnectWatch();
    syncPlayButton();
  });
  audio.addEventListener("pause", () => {
    if (!hasError) statusHost.replaceChildren();
    syncPlayButton();
  });
  audio.addEventListener("ended", () => {
    if (!hasError) statusHost.replaceChildren();
    syncPlayButton();
    updateProgress();
  });
  audio.addEventListener("waiting", () => {
    if (!audio.paused) statusHost.replaceChildren(el("span", { class: "audio-note" }, "Loading…"));
  });

  audio.addEventListener("error", () => {
    if (!attached || destroyed) return;
    syncPlayButton();
    updateProgress();
    if (isBlob) {
      probeAbort?.abort();
      const controller = new AbortController();
      probeAbort = controller;
      void probeMediaStatus(from, controller.signal).then((status) => {
        if (destroyed || controller.signal.aborted) return;
        if (status === CLEARED) {
          wasCleared(from);
          cleanup();
          redraw(cleared);
          return;
        }
        showRetry();
      });
    } else {
      showRetry();
    }
  });

  if (isWhole) {
    attachSource();
  } else {
    whenSeen(root, attachSource);
  }

  return root;
}

export const sound: Component<SoundBlock> = {
  has: () => "line",
  opensAnywhere: true,
  draws(block, { name, line, cleared }) {
    return renderAudio(block, name, false, line, cleared);
  },
  whole(block, { name, cleared }) {
    return renderAudio(block, name, true, undefined, cleared);
  },
};
