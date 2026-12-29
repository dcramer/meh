import { el, icon } from "../dom.ts";
import { whenSeen } from "../image-loader.ts";
import { address, blobUrl, redraw, videoBlobUrl, wasCleared } from "../media-store.ts";
import { formatDuration } from "../media/format.ts";
import { type VideoInfo, VideoStream, fetchVideoInfo } from "../media/stream.ts";
import type { Component, Files } from "./component.ts";

const CLEARED = 410;

function streamUrls(block: Files): { baseUrl: string | null; directUrl: string } {
  const { mime, data, mark } = block;
  if (!("blob" in data)) {
    return { baseUrl: null, directUrl: address(mime, data, mark) };
  }
  return { baseUrl: videoBlobUrl(data.blob.id), directUrl: blobUrl(data, mark) };
}

function makeQualityPicker(
  info: VideoInfo,
  onPick: (id: string | null) => void,
): { select: HTMLSelectElement; updateActive: (label: string, isAuto: boolean) => void } {
  const autoOpt = el("option", {}, "Auto");
  autoOpt.value = "auto";
  const opts = [autoOpt];
  for (const variant of [...info.variants].reverse()) {
    const opt = el("option", {}, variant.label);
    opt.value = variant.id;
    opts.push(opt);
  }
  const select = el("select", { class: "video-quality", label: "Video quality" }, ...opts);
  select.addEventListener("change", () => onPick(select.value === "auto" ? null : select.value));
  const updateActive = (label: string, isAuto: boolean) => {
    autoOpt.textContent = isAuto ? `Auto · ${label}` : "Auto";
  };
  return { select, updateActive };
}

function renderVideo(block: Files, name: string, isWhole: boolean, line: HTMLElement | undefined, cleared: () => void): HTMLElement {
  const { baseUrl, directUrl } = streamUrls(block);

  const player = el("video");
  player.controls = true;
  player.playsInline = true;
  player.preload = "none";

  const poster = el("img", { class: "video-poster" });
  poster.alt = "";
  poster.decoding = "async";
  poster.hidden = true;

  const badge = el("span", { class: "video-badge", hidden: true });
  const playBtn = el("button", { class: "video-play", label: `Play ${name}` }, el("span", {}, icon("play")));
  const overlay = el("div", { class: "video-overlay" }, poster, playBtn, badge);
  const stage = el("div", { class: "video-stage" }, player, overlay);

  const statusHost = line ?? el("span", { class: "video-status" });
  const footer = isWhole ? el("div", { class: "video-foot" }, statusHost) : null;
  const root = isWhole ? el("div", { class: "whole whole-video", label: name }, stage, footer) : el("div", { class: "preview video-card" }, stage);

  let info: VideoInfo | null = null;
  let infoReady: Promise<VideoInfo | null> | null = null;
  let posterRequested = false;
  let stream: VideoStream | null = null;
  let started = false;
  let qualityControl: ReturnType<typeof makeQualityPicker> | null = null;

  const setAspect = (width: number, height: number) => {
    if (width > 0 && height > 0) {
      stage.style.setProperty("--ratio", `${width} / ${height}`);
    }
  };

  player.addEventListener("loadedmetadata", () => {
    setAspect(player.videoWidth, player.videoHeight);
    if (!badge.textContent && Number.isFinite(player.duration) && player.duration > 0) {
      badge.textContent = formatDuration(player.duration);
    }
  });

  const handleCleared = () => {
    if ("blob" in block.data) wasCleared(directUrl);
    stream?.destroy();
    stream = null;
    redraw(cleared);
  };

  const restoreQualityControl = () => {
    if (qualityControl) statusHost.replaceChildren(qualityControl.select);
    else statusHost.replaceChildren();
  };

  const showRetry = (why: string, resumeExisting: boolean) => {
    statusHost.replaceChildren(
      el("span", {}, why),
      " ",
      el("button", {
        class: "link",
        onclick: () => {
          if (resumeExisting && stream) {
            restoreQualityControl();
            stream.retryFromCurrentTime();
          } else {
            started = false;
            info = null;
            infoReady = null;
            void beginPlayback(true);
          }
        },
      }, "Try again"),
    );
  };

  const loadMetadata = () => {
    if (!baseUrl) return;
    if (!posterRequested) {
      posterRequested = true;
      const posterUrl = `${baseUrl}/poster.jpg`;
      if (isWhole) {
        player.poster = posterUrl;
      } else {
        poster.onload = () => {
          poster.hidden = false;
          poster.classList.add("fades");
          if (!info?.width) setAspect(poster.naturalWidth, poster.naturalHeight);
        };
        poster.onerror = () => {
          poster.hidden = true;
        };
        poster.src = posterUrl;
      }
    }

    if (infoReady) return;
    const pending = fetchVideoInfo(baseUrl).then(({ status, info: fetched }) => {
      if (status === CLEARED) {
        handleCleared();
        return null;
      }
      if (fetched) {
        info = fetched;
        setAspect(fetched.width, fetched.height);
        const dur = formatDuration(fetched.duration);
        if (dur) {
          badge.textContent = dur;
          badge.hidden = false;
        }
      } else if (status === 0 || status >= 500) {
        if (infoReady === pending) infoReady = null;
      }
      return fetched;
    });
    infoReady = pending;
  };

  const beginPlayback = async (autoplay: boolean) => {
    if (started) return;
    started = true;
    overlay.hidden = true;
    stage.classList.add("is-playing");
    statusHost.replaceChildren(el("span", { class: "video-note" }, "Loading…"));

    if (!baseUrl) {
      player.src = directUrl;
      statusHost.replaceChildren();
      if (autoplay) void player.play().catch(() => {});
      return;
    }

    loadMetadata();
    const resolved = info ?? (await infoReady);
    if (!root.isConnected) return;

    stream?.destroy();
    qualityControl = null;
    statusHost.replaceChildren();

    if (resolved && resolved.mode === "hls" && resolved.variants.length > 1) {
      qualityControl = makeQualityPicker(resolved, (id) => stream?.setQuality(id));
      statusHost.replaceChildren(qualityControl.select);
    }

    stream = new VideoStream(player, baseUrl, directUrl, resolved, {
      onQuality(active, isAuto) {
        qualityControl?.updateActive(active.label, isAuto);
      },
      onCleared: handleCleared,
      onError() {
        showRetry("Couldn't play.", true);
      },
    });
    stream.start();
    if (stream.mode !== "mse" && qualityControl) {
      qualityControl = null;
      statusHost.replaceChildren();
    }
    if (autoplay) void player.play().catch(() => {});
  };

  playBtn.addEventListener("click", () => void beginPlayback(true));
  overlay.addEventListener("click", (event) => {
    if (event.target === playBtn || playBtn.contains(event.target as Node)) return;
    void beginPlayback(true);
  });

  player.addEventListener("error", () => {
    if (!started) return;
    if (stream && stream.mode === "mse") return;
    showRetry("Couldn't play.", !!stream);
  });

  if (isWhole) {
    void beginPlayback(false);
  } else {
    whenSeen(root, loadMetadata);
  }

  return root;
}

export const video: Component<Files> = {
  has: () => "line",
  opensAnywhere: true,
  draws(block, { name, line, cleared }) {
    return renderVideo(block, name, false, line, cleared);
  },
  whole(block, { name, cleared }) {
    return renderVideo(block, name, true, undefined, cleared);
  },
};
