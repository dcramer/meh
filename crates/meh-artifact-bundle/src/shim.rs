use crate::{BundleTarget, VIRTUAL_ORIGIN, escape_script_json};
use meh_proto::artifact::ArtifactSummary;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(crate) fn render_head_snippet(
    summary: &ArtifactSummary,
    include_state: Option<&Value>,
    target: BundleTarget,
    virtual_assets: &BTreeMap<String, (String, String)>,
    import_map_tag: &str,
) -> String {
    let boot = json!({
        "name": summary.name,
        "icon": summary.icon,
        "version": summary.latest_version,
        "schemaVersion": summary.state_schema_version,
        "platform": target.platform(),
        "state": include_state.cloned().unwrap_or_else(|| json!({})),
        "assets": virtual_assets,
        "virtualOrigin": VIRTUAL_ORIGIN,
    });
    let boot_json = escape_script_json(&boot.to_string());
    format!(
        "<meta name=\"color-scheme\" content=\"dark light\">\
         <style>@layer meh {{\
           :root {{ color-scheme: dark light;\
             --meh-background: #191a1d; --meh-raised: #28292c; --meh-raised-more: #36373a;\
             --meh-line: #3c3d40; --meh-text: #f1efeb; --meh-quiet: #acabaa;\
             --meh-focus: #bbdbe4; --meh-needs-you: #f0b341; --meh-failed: #ef7b62;\
             --meh-news: #7cc4dc; --meh-added: #7fc08a; --meh-removed: #ef7b62;\
           }}\
           @media (prefers-color-scheme: light) {{\
             :root:not([data-theme=\"dark\"]) {{\
               --meh-background: #ffffff; --meh-raised: #f0eeea; --meh-raised-more: #d8d6d2;\
               --meh-line: #d5d3cf; --meh-text: #1b1c1e; --meh-quiet: #555658;\
               --meh-focus: #215e75; --meh-needs-you: #b87503; --meh-failed: #c4412a;\
               --meh-news: #167796; --meh-added: #1f7a3f; --meh-removed: #c13e27;\
             }}\
           }}\
           :root[data-theme=\"light\"] {{\
             color-scheme: light;\
             --meh-background: #ffffff; --meh-raised: #f0eeea; --meh-raised-more: #d8d6d2;\
             --meh-line: #d5d3cf; --meh-text: #1b1c1e; --meh-quiet: #555658;\
             --meh-focus: #215e75; --meh-needs-you: #b87503; --meh-failed: #c4412a;\
             --meh-news: #167796; --meh-added: #1f7a3f; --meh-removed: #c13e27;\
           }}\
           :root[data-theme=\"dark\"] {{ color-scheme: dark; }}\
           html, body {{ background: var(--meh-background, transparent); color: var(--meh-text, inherit);\
             font-family: -apple-system, BlinkMacSystemFont, \"Geist\", system-ui, sans-serif; }}\
         }}</style>\
         {import_map_tag}\
         <script>{SHIM_BEFORE}{boot_json}{SHIM_AFTER}</script>"
    )
}

const SHIM_BEFORE: &str = r#"(function(){
for (const k of ["RTCPeerConnection","webkitRTCPeerConnection","mozRTCPeerConnection","RTCDataChannel","WebTransport"]) {
  try { Object.defineProperty(window, k, { value: undefined, configurable: false, writable: false }); } catch (_) {}
}
const boot = "#;

const SHIM_AFTER: &str = r#";
const root = document.documentElement;
const encoder = new TextEncoder();
const MAX_VIEW_STATE_BYTES = 32768;
const MAX_DOWNLOAD_BYTES = 4 * 1024 * 1024;
const MAX_COPY_BYTES = 256 * 1024;
const cloneObj = (v) => JSON.parse(JSON.stringify(v));
const isSafeKey = (k) => k !== "__proto__" && k !== "constructor" && k !== "prototype";
const hasParentBridge = boot.platform === "public" && window.parent && window.parent !== window;

const mediaLight = window.matchMedia && window.matchMedia("(prefers-color-scheme: light)");
let curTheme = mediaLight && mediaLight.matches ? "light" : "dark";
root.dataset.theme = curTheme;
root.dataset.platform = boot.platform;

let curState = (boot.state && typeof boot.state === "object" && !Array.isArray(boot.state)) ? boot.state : {};
let curViewState = null;
let curRev = 0;
const curSchema = Number(boot.schemaVersion || 1);
const stateWatchers = new Set();
const contextWatchers = new Set();
const pendingCalls = new Map();
let lastId = 0;

const notifyState = () => {
  const snap = cloneObj(curState);
  const info = { rev: curRev, schemaVersion: curSchema, pending: 0, hasConflict: false };
  for (const fn of stateWatchers) { try { fn(snap, info); } catch (_) {} }
};

const notifyContext = () => {
  const ctx = { theme: curTheme, platform: boot.platform };
  for (const fn of contextWatchers) { try { fn(ctx); } catch (_) {} }
};

const setTheme = (theme, style) => {
  if (theme !== "dark" && theme !== "light") return;
  curTheme = theme;
  root.dataset.theme = curTheme;
  root.style.setProperty("color-scheme", curTheme);
  if (style && typeof style === "object") {
    for (const [k, v] of Object.entries(style)) {
      if (k.startsWith("--")) root.style.setProperty(k, String(v));
    }
  }
  notifyContext();
};

if (mediaLight && typeof mediaLight.addEventListener === "function") {
  mediaLight.addEventListener("change", (e) => {
    if (!hasParentBridge) setTheme(e.matches ? "light" : "dark");
  });
}

let bridgePort = null;
if (hasParentBridge) {
  const ch = new MessageChannel();
  bridgePort = ch.port1;
  bridgePort.onmessage = ({ data }) => {
    let ev;
    try { ev = typeof data === "string" ? JSON.parse(data) : data; } catch (_) { return; }
    if (!ev || typeof ev !== "object") return;
    if (ev.type === "theme_changed") {
      setTheme(ev.theme, ev.style);
    } else if (ev.type === "resolved") {
      const call = pendingCalls.get(ev.id);
      pendingCalls.delete(ev.id);
      if (call) call.resolve(ev.result);
    } else if (ev.type === "rejected") {
      const call = pendingCalls.get(ev.id);
      pendingCalls.delete(ev.id);
      if (call) call.reject(new Error(ev.reason || "rejected"));
    }
  };
  window.parent.postMessage({ mehPublicView: 1 }, "*", [ch.port2]);
}

const callParent = (msg) => new Promise((resolve, reject) => {
  const id = ++lastId;
  pendingCalls.set(id, { resolve, reject });
  window.parent.postMessage({ mehPublicRequest: JSON.stringify({ ...msg, id }) }, "*");
});

const base64ToBytes = (b64) => {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
};

const bytesToBase64 = (bytes) => {
  let bin = "";
  const chunk = 8192;
  for (let i = 0; i < bytes.length; i += chunk) {
    bin += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(bin);
};

const assets = boot.assets && typeof boot.assets === "object" ? boot.assets : {};
const resolveVirtualAsset = (input) => {
  const raw = typeof input === "string" ? input : (input instanceof URL ? input.href : (input && typeof input.url === "string" ? input.url : ""));
  if (!raw) return null;
  const candidates = [];
  const strip = (s) => {
    const clean = s.split(/[?#]/)[0];
    try { return decodeURIComponent(clean); } catch (_) { return clean; }
  };
  const vPrefix = boot.virtualOrigin + "/";
  if (raw.startsWith(vPrefix)) {
    candidates.push(strip(raw.slice(vPrefix.length)));
  } else if (raw.startsWith("./")) {
    candidates.push(strip(raw.slice(2)));
  } else if (raw.startsWith("/") && !raw.startsWith("//")) {
    candidates.push(strip(raw.slice(1)));
  } else if (!/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(raw)) {
    candidates.push(strip(raw));
  } else if (document.baseURI) {
    try {
      const base = new URL(document.baseURI);
      const u = new URL(raw);
      if (u.origin === base.origin) {
        const baseDir = base.pathname.slice(0, base.pathname.lastIndexOf("/") + 1);
        if (u.pathname.startsWith(baseDir)) candidates.push(strip(u.pathname.slice(baseDir.length)));
        candidates.push(strip(u.pathname.replace(/^\/+/, "")));
      }
    } catch (_) {}
  }
  for (const key of candidates) {
    const clean = key.replace(/^\/+/, "");
    if (Object.prototype.hasOwnProperty.call(assets, clean)) return assets[clean];
  }
  return null;
};

const origFetch = typeof window.fetch === "function" ? window.fetch.bind(window) : null;
window.fetch = function(input, init) {
  const hit = resolveVirtualAsset(input);
  if (hit) {
    const bytes = base64ToBytes(hit[1]);
    return Promise.resolve(new Response(bytes, { status: 200, headers: { "Content-Type": hit[0] } }));
  }
  if (origFetch) return origFetch(input, init);
  return Promise.reject(new TypeError("Network access is disabled in standalone artifacts"));
};

const applyLocalOps = (obj, ops) => {
  let rootObj = cloneObj(obj);
  for (const op of ops) {
    if (!op || typeof op !== "object") continue;
    if (op.op === "replace_root" && op.value && typeof op.value === "object" && !Array.isArray(op.value)) {
      rootObj = cloneObj(op.value);
      continue;
    }
    const path = Array.isArray(op.path) ? op.path : [];
    if (path.some((k) => typeof k !== "string" || !isSafeKey(k))) continue;
    if (op.op === "merge" && path.length === 0 && op.value && typeof op.value === "object") {
      for (const [k, v] of Object.entries(op.value)) { if (isSafeKey(k)) rootObj[k] = cloneObj(v); }
      continue;
    }
    if (path.length === 0) continue;
    let cur = rootObj;
    for (let i = 0; i < path.length - 1; i++) {
      const seg = path[i];
      if (!cur[seg] || typeof cur[seg] !== "object" || Array.isArray(cur[seg])) cur[seg] = {};
      cur = cur[seg];
    }
    const leaf = path[path.length - 1];
    if (op.op === "set") cur[leaf] = cloneObj(op.value);
    else if (op.op === "delete") delete cur[leaf];
    else if (op.op === "merge" && op.value && typeof op.value === "object") {
      const base = (cur[leaf] && typeof cur[leaf] === "object" && !Array.isArray(cur[leaf])) ? cur[leaf] : {};
      for (const [k, v] of Object.entries(op.value)) { if (isSafeKey(k)) base[k] = cloneObj(v); }
      cur[leaf] = base;
    }
  }
  return rootObj;
};

const diffToOps = (before, after, prefix) => {
  const ops = [];
  const keys = new Set([...Object.keys(before || {}), ...Object.keys(after || {})]);
  for (const k of keys) {
    if (!isSafeKey(k)) continue;
    const p = prefix.concat([k]);
    const hasA = Object.prototype.hasOwnProperty.call(before, k);
    const hasB = Object.prototype.hasOwnProperty.call(after, k);
    if (!hasB) ops.push({ op: "delete", path: p });
    else if (!hasA) ops.push({ op: "set", path: p, value: after[k] });
    else {
      const va = before[k], vb = after[k];
      if (JSON.stringify(va) === JSON.stringify(vb)) continue;
      if (va && vb && typeof va === "object" && typeof vb === "object" && !Array.isArray(va) && !Array.isArray(vb)) {
        ops.push(...diffToOps(va, vb, p));
      } else ops.push({ op: "set", path: p, value: vb });
    }
  }
  return ops;
};

const validOpenUrl = (raw) => {
  const u = String(raw || "").trim();
  if (!u || u.length > 2048) return null;
  if (/[\u0000-\u001f\u007f\u200b-\u200f\u202a-\u202e\u2066-\u2069]/.test(u)) return null;
  if (!/^(https?:\/\/|mailto:)/i.test(u)) return null;
  return u;
};

const redactedContext = () => ({
  artifact: {
    name: boot.name,
    ...(boot.icon ? { icon: boot.icon } : {}),
    version: boot.version,
  },
});

const noop = () => {};
const ok = () => Promise.resolve();
const arr = () => Promise.resolve([]);

const meh = {
  state: {
    get value() { return cloneObj(curState); },
    get pending() { return 0; },
    get rev() { return curRev; },
    get hasConflict() { return false; },
    async get() { return cloneObj(curState); },
    watch(fn) {
      if (typeof fn !== "function") return noop;
      stateWatchers.add(fn);
      try { fn(cloneObj(curState), { rev: curRev, schemaVersion: curSchema, pending: 0, hasConflict: false }); } catch (_) {}
      return () => stateWatchers.delete(fn);
    },
    mutate(ops) {
      if (!Array.isArray(ops) || ops.length === 0) return Promise.resolve(cloneObj(curState));
      curState = applyLocalOps(curState, ops);
      curRev += 1;
      notifyState();
      return Promise.resolve(cloneObj(curState));
    },
    change(fn) {
      if (typeof fn !== "function") return Promise.reject(new Error("change requires a function"));
      const before = cloneObj(curState);
      const draft = cloneObj(curState);
      fn(draft);
      const ops = diffToOps(before, draft, []);
      return ops.length ? meh.state.mutate(ops) : Promise.resolve(cloneObj(curState));
    },
  },
  view: {
    get() { return curViewState === null ? null : cloneObj(curViewState); },
    set(value) {
      const next = value === undefined ? null : value;
      const serialized = JSON.stringify(next);
      if (serialized === undefined) return;
      if (encoder.encode(serialized).length > MAX_VIEW_STATE_BYTES) {
        throw new Error("meh.view.set: view state exceeds 32 KiB limit");
      }
      curViewState = JSON.parse(serialized);
    },
  },
  get theme() { return curTheme; },
  get platform() { return boot.platform; },
  on_context(fn) {
    if (typeof fn !== "function") return noop;
    contextWatchers.add(fn);
    try { fn({ theme: curTheme, platform: boot.platform }); } catch (_) {}
    return () => contextWatchers.delete(fn);
  },
  send() { return Promise.resolve({ sent: false }); },
  copy(text) {
    const s = String(text ?? "");
    if (encoder.encode(s).length > MAX_COPY_BYTES) return Promise.reject(new Error("copy text too large"));
    if (hasParentBridge) return callParent({ type: "copy", text: s });
    return navigator.clipboard && navigator.clipboard.writeText ? navigator.clipboard.writeText(s) : ok();
  },
  async download(data, name) {
    const blob = data instanceof Blob ? data : new Blob([typeof data === "string" ? data : JSON.stringify(data, null, 2)], { type: "application/octet-stream" });
    const buf = new Uint8Array(await blob.arrayBuffer());
    if (buf.byteLength > MAX_DOWNLOAD_BYTES) throw new Error("download exceeds 4 MiB limit");
    const safeName = String(name || "artifact-export.txt");
    if (hasParentBridge) {
      return callParent({ type: "download", name: safeName, mime: blob.type || "application/octet-stream", data_base64: bytesToBase64(buf) });
    }
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = safeName;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  },
  openLink(url) {
    const valid = validOpenUrl(url);
    if (!valid) return Promise.reject(new Error("invalid link URL"));
    if (hasParentBridge) return callParent({ type: "open_link", url: valid });
    window.open(valid, "_blank", "noopener,noreferrer");
    return ok();
  },
  toast(message) {
    if (hasParentBridge) return callParent({ type: "toast", message: String(message || "").slice(0, 240) });
    return ok();
  },
  openThread: ok,
  openArtifact: ok,
  openFile: ok,
  query(topic) {
    return String(topic || "") === "context" ? Promise.resolve(redactedContext()) : arr();
  },
  context() { return Promise.resolve(redactedContext()); },
  devices: arr,
  profiles: arr,
  projects: arr,
  spaces: arr,
  threads: arr,
  prs: arr,
  artifacts: arr,
  automations: arr,
  subscribe() { return noop; },
};
Object.defineProperty(window, "meh", { value: Object.freeze(meh), configurable: false, writable: false });
})();"#;
