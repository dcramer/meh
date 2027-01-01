const MAX_UNCOMPRESSED_BYTES = 8 * 1024 * 1024;
const MAX_DOWNLOAD_BYTES = 4 * 1024 * 1024;
const MAX_COPY_BYTES = 256 * 1024;
const TOKEN_RE = /^[A-Za-z0-9_-]{22,48}$/;

const titleEl = document.getElementById("artifact-title");
const statusEl = document.getElementById("status");
const sandboxFrame = document.getElementById("sandbox-frame");
const themeToggle = document.getElementById("theme-toggle");
const reportButton = document.getElementById("report");
const reportBackdrop = document.getElementById("report-backdrop");
const reportMessage = document.getElementById("report-message");
const reportEmail = document.getElementById("report-email");
const reportError = document.getElementById("report-error");
const reportCancel = document.getElementById("report-cancel");
const reportSend = document.getElementById("report-send");
const toastEl = document.getElementById("toast");
const modalBackdrop = document.getElementById("modal-backdrop");
const modalTitle = document.getElementById("modal-title");
const modalBody = document.getElementById("modal-body");
const modalCancel = document.getElementById("modal-cancel");
const modalConfirm = document.getElementById("modal-confirm");

let curTheme = window.matchMedia && window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
let bridgePort = null;
let toastTimer = null;
let modalOpen = false;
let lastActionAt = 0;

function applyTheme(next) {
  curTheme = next === "light" ? "light" : "dark";
  document.documentElement.dataset.theme = curTheme;
  themeToggle.textContent = curTheme === "dark" ? "Light" : "Dark";
  if (bridgePort) {
    bridgePort.postMessage(JSON.stringify({ type: "theme_changed", theme: curTheme }));
  }
}

themeToggle.addEventListener("click", () => {
  applyTheme(curTheme === "dark" ? "light" : "dark");
});
applyTheme(curTheme);

function showToast(message) {
  toastEl.textContent = cleanDisplayText(String(message || ""), 200);
  toastEl.classList.remove("hidden");
  if (toastTimer) clearTimeout(toastTimer);
  toastTimer = setTimeout(() => toastEl.classList.add("hidden"), 2500);
}

function cleanDisplayText(raw, maxLen) {
  return raw.replace(/[\u0000-\u001f\u007f\u200b-\u200f\u202a-\u202e\u2066-\u2069]/g, "").trim().slice(0, maxLen);
}

function sanitizeFilename(raw) {
  const cleaned = cleanDisplayText(String(raw || "download.bin"), 120)
    .replace(/[/\\:*?"<>|]/g, "_")
    .replace(/^\.+/, "");
  return cleaned || "download.bin";
}

function extractSafeTitle(html) {
  const match = /<title[^>]*>([^<]{1,200})<\/title>/i.exec(html);
  if (!match) return null;
  const decoded = match[1]
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'");
  return cleanDisplayText(decoded, 120) || null;
}

function confirmAction(title, body, confirmLabel) {
  if (modalOpen) return Promise.resolve(false);
  modalOpen = true;
  modalTitle.textContent = title;
  modalBody.textContent = body;
  modalConfirm.textContent = confirmLabel;
  modalBackdrop.classList.remove("hidden");
  return new Promise((resolve) => {
    const finish = (ok) => {
      modalOpen = false;
      modalBackdrop.classList.add("hidden");
      modalCancel.removeEventListener("click", onCancel);
      modalConfirm.removeEventListener("click", onConfirm);
      resolve(ok);
    };
    const onCancel = () => finish(false);
    const onConfirm = () => finish(true);
    modalCancel.addEventListener("click", onCancel);
    modalConfirm.addEventListener("click", onConfirm);
  });
}

function replyPort(id, ok, payload) {
  if (!bridgePort || typeof id !== "number") return;
  bridgePort.postMessage(
    JSON.stringify(ok ? { type: "resolved", id, result: payload } : { type: "rejected", id, reason: payload }),
  );
}

async function handleBridgeRequest(raw) {
  let req;
  try {
    req = JSON.parse(raw);
  } catch {
    return;
  }
  if (!req || typeof req !== "object" || typeof req.id !== "number") return;
  const id = req.id;

  const now = Date.now();
  if (now - lastActionAt < 350) {
    return replyPort(id, false, "too many requests");
  }

  if (req.type === "toast") {
    lastActionAt = now;
    showToast(req.message);
    return replyPort(id, true, null);
  }

  lastActionAt = now;
  const userActive = !navigator.userActivation || navigator.userActivation.isActive;

  if (req.type === "copy") {
    const text = String(req.text ?? "");
    if (new TextEncoder().encode(text).byteLength > MAX_COPY_BYTES) {
      return replyPort(id, false, "text is too large");
    }
    if (userActive) {
      try {
        await navigator.clipboard.writeText(text);
        showToast("Copied to clipboard");
        return replyPort(id, true, null);
      } catch {}
    }
    const preview = cleanDisplayText(text, 240);
    const ok = await confirmAction("Copy to clipboard?", preview, "Copy");
    if (!ok) return replyPort(id, false, "cancelled");
    try {
      await navigator.clipboard.writeText(text);
      showToast("Copied to clipboard");
      return replyPort(id, true, null);
    } catch {
      return replyPort(id, false, "clipboard permission denied");
    }
  }

  if (!userActive) {
    return replyPort(id, false, "needs a click or a key");
  }

  if (req.type === "open_link") {
    const urlStr = String(req.url ?? "").trim();
    if (!/^(https?:\/\/|mailto:)/i.test(urlStr) || urlStr.length > 2048 || /[\u0000-\u001f\u007f\u200b-\u200f\u202a-\u202e\u2066-\u2069]/.test(urlStr)) {
      return replyPort(id, false, "invalid link URL");
    }
    let displayOrigin = urlStr;
    try {
      const parsed = new URL(urlStr);
      displayOrigin = parsed.protocol === "mailto:" ? urlStr : `${parsed.origin}\n\n${urlStr}`;
    } catch {
      return replyPort(id, false, "invalid link URL");
    }
    const ok = await confirmAction("Open external link?", `This shared artifact wants to open:\n\n${displayOrigin}`, "Open link");
    if (!ok) return replyPort(id, false, "cancelled");
    window.open(urlStr, "_blank", "noopener,noreferrer");
    return replyPort(id, true, null);
  }

  if (req.type === "download") {
    const name = sanitizeFilename(req.name);
    const mime = cleanDisplayText(String(req.mime || "application/octet-stream"), 80) || "application/octet-stream";
    const b64 = String(req.data_base64 ?? "");
    let bytes;
    try {
      const bin = atob(b64);
      if (bin.length > MAX_DOWNLOAD_BYTES) {
        return replyPort(id, false, "download exceeds 4 MiB limit");
      }
      bytes = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    } catch {
      return replyPort(id, false, "invalid download data");
    }
    const kb = Math.max(1, Math.round(bytes.byteLength / 1024));
    const ok = await confirmAction(
      "Download file?",
      `This shared artifact wants to save "${name}" (${kb} KB, ${mime}) to your computer.`,
      "Download",
    );
    if (!ok) return replyPort(id, false, "cancelled");
    const blob = new Blob([bytes], { type: "application/octet-stream" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = name;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    return replyPort(id, true, null);
  }

  return replyPort(id, false, "unsupported request");
}

async function gunzipBounded(response, maxBytes) {
  if (!response.body || typeof DecompressionStream === "undefined") {
    throw new Error("Browser does not support streaming decompression");
  }
  let total = 0;
  const limiter = new TransformStream({
    transform(chunk, controller) {
      total += chunk.byteLength;
      if (total > maxBytes) {
        controller.error(new Error("Artifact exceeds maximum size"));
        return;
      }
      controller.enqueue(chunk);
    },
  });
  const stream = response.body.pipeThrough(new DecompressionStream("gzip")).pipeThrough(limiter);
  const reader = stream.getReader();
  const chunks = [];
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    chunks.push(value);
  }
  const out = new Uint8Array(total);
  let offset = 0;
  for (const c of chunks) {
    out.set(c, offset);
    offset += c.byteLength;
  }
  return new TextDecoder().decode(out);
}

async function loadConfig() {
  try {
    const res = await fetch("/config.json");
    if (res.ok) return await res.json();
  } catch {}
  return { sandboxOrigin: "", takesReports: false };
}

function offerReport(token) {
  reportButton.classList.remove("hidden");
  reportButton.addEventListener("click", () => {
    if (modalOpen) return;
    modalOpen = true;
    reportError.textContent = "";
    reportBackdrop.classList.remove("hidden");
    reportMessage.focus();
  });
  const close = () => {
    modalOpen = false;
    reportBackdrop.classList.add("hidden");
  };
  const allowSending = () => {
    reportSend.disabled = reportMessage.readOnly || !reportMessage.value.trim();
  };
  reportMessage.addEventListener("input", allowSending);
  reportCancel.addEventListener("click", close);
  reportBackdrop.addEventListener("keydown", (event) => {
    if (event.key === "Escape") close();
  });
  reportSend.addEventListener("click", async () => {
    reportMessage.readOnly = true;
    allowSending();
    reportError.textContent = "";
    const failed = await sendReport({ token, message: reportMessage.value, email: reportEmail.value.trim() });
    reportMessage.readOnly = false;
    if (failed) {
      reportError.textContent = failed;
    } else {
      reportMessage.value = "";
      if (!reportBackdrop.classList.contains("hidden")) close();
      showToast("Reported. Thank you.");
    }
    allowSending();
  });
}

async function sendReport(report) {
  try {
    const res = await fetch("/api/report", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(report) });
    return res.ok ? null : (await res.json()).error;
  } catch {
    return "Couldn’t send it. Try again.";
  }
}

function tokenFromPath() {
  const parts = window.location.pathname.split("/").filter(Boolean);
  if (parts.length !== 2 || parts[0] !== "s") return null;
  return TOKEN_RE.test(parts[1]) ? parts[1] : null;
}

async function boot() {
  const token = tokenFromPath();
  if (!token) {
    statusEl.textContent = "This link is not valid.";
    return;
  }

  const config = await loadConfig();
  if (config.takesReports) offerReport(token);

  let html;
  try {
    const res = await fetch(`/b/${token}.bin`);
    if (res.status === 404) {
      statusEl.textContent = "This page is no longer shared.";
      return;
    }
    if (!res.ok) {
      statusEl.textContent = `Could not load this artifact (HTTP ${res.status}).`;
      return;
    }
    html = await gunzipBounded(res, MAX_UNCOMPRESSED_BYTES);
  } catch (err) {
    statusEl.textContent = err instanceof Error ? err.message : "Could not load this artifact.";
    return;
  }

  const safeTitle = extractSafeTitle(html);
  if (safeTitle) {
    titleEl.textContent = safeTitle;
    document.title = `${safeTitle} · Shared via meh`;
  }

  const sandboxUrl = config.sandboxOrigin
    ? `${String(config.sandboxOrigin).replace(/\/+$/, "")}/sandbox.html`
    : "/sandbox.html";

  let mounted = false;
  window.addEventListener("message", (event) => {
    if (event.source !== sandboxFrame.contentWindow || !event.data || typeof event.data !== "object") {
      return;
    }
    if (event.data.mehSandboxReady === 1) {
      if (mounted) return;
      mounted = true;
      sandboxFrame.contentWindow.postMessage({ mehSandboxLoad: 1, html }, "*");
      statusEl.classList.add("hidden");
      sandboxFrame.classList.remove("hidden");
      return;
    }
    if (event.data.mehPublicView === 1 && event.ports && event.ports[0]) {
      bridgePort = event.ports[0];
      bridgePort.postMessage(JSON.stringify({ type: "theme_changed", theme: curTheme }));
      return;
    }
    if (typeof event.data.mehPublicRequest === "string") {
      void handleBridgeRequest(event.data.mehPublicRequest);
    }
  });

  sandboxFrame.src = sandboxUrl;
}

void boot();
