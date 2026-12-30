use meh_proto::{
    living_artifact::{INDEX_HTML, guess_mime, validate_rel_path},
    ui::html_page::{Platform, Theme},
};
use rand::RngExt as _;
use serde_json::Value;
use std::collections::BTreeMap;

const MAX_REGISTERED_DOCUMENTS: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleResponse {
    pub mime: String,
    pub body: Vec<u8>,
    pub csp: String,
}

#[derive(Clone, Debug)]
pub struct ArtifactDocumentOptions {
    pub theme: Theme,
    pub platform: Platform,
    pub style: BTreeMap<String, String>,
    pub initial_state: Value,
    pub state_rev: u64,
    pub state_schema_version: u32,
    pub pending: usize,
    pub has_conflict: bool,
}

struct RegisteredBundle {
    token: String,
    origin: String,
    index_html: Option<Vec<u8>>,
    assets: BTreeMap<String, (String, Vec<u8>)>,
}

#[derive(Default)]
pub struct ArtifactBundleStore {
    bundles: BTreeMap<u64, RegisteredBundle>,
}

impl ArtifactBundleStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(
        &mut self,
        document: u64,
        origin: &str,
        index_html: Vec<u8>,
        assets: BTreeMap<String, (String, Vec<u8>)>,
    ) -> String {
        if self.bundles.len() >= MAX_REGISTERED_DOCUMENTS {
            self.bundles.pop_first();
        }
        let token = format!("{:032x}", rand::rng().random::<u128>());
        let clean_origin = origin.trim_end_matches('/').to_owned();
        self.bundles.insert(
            document,
            RegisteredBundle {
                token: token.clone(),
                origin: clean_origin,
                index_html: Some(index_html),
                assets,
            },
        );
        format!("{token}/{INDEX_HTML}")
    }

    pub fn serve(
        &mut self,
        request_path: &str,
        is_document_navigation: bool,
    ) -> Option<BundleResponse> {
        let trimmed = request_path.split(['?', '#']).next()?;
        let without_leading = trimmed.strip_prefix('/')?;
        let (token, raw_rel) = without_leading.split_once('/')?;
        if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let decoded = decode_url_path(raw_rel)?;
        let clean_rel = validate_rel_path(&decoded).ok()?;
        let bundle = self.bundles.values_mut().find(|b| b.token == token)?;
        let csp = bundle_csp(&bundle.origin, &bundle.token);

        if clean_rel == INDEX_HTML {
            let body = bundle.index_html.take()?;
            return Some(BundleResponse {
                mime: "text/html; charset=utf-8".to_owned(),
                body,
                csp,
            });
        }

        if is_document_navigation {
            return None;
        }

        let (mime, bytes) = bundle.assets.get(&clean_rel)?;
        Some(BundleResponse {
            mime: mime.clone(),
            body: bytes.clone(),
            csp,
        })
    }

    pub fn revoke(&mut self, document: u64) {
        self.bundles.remove(&document);
    }

    pub fn clear(&mut self) {
        self.bundles.clear();
    }
}

pub fn bundle_csp(origin: &str, token: &str) -> String {
    let base = format!("{}/{}/", origin.trim_end_matches('/'), token);
    format!(
        "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' {base}; \
         style-src 'unsafe-inline' {base}; img-src data: blob: {base}; \
         font-src data: {base}; connect-src {base}; worker-src 'none'; \
         frame-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'"
    )
}

fn decode_url_path(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            let byte = u8::from_str_radix(hex, 16).ok()?;
            if byte == 0 || byte == b'\\' {
                return None;
            }
            out.push(byte);
            i += 3;
            continue;
        }
        if bytes[i] == 0 || bytes[i] == b'\\' {
            return None;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

pub type BundleAssets = BTreeMap<String, (String, Vec<u8>)>;

pub fn prepare_bundle_assets(
    files: &BTreeMap<String, Vec<u8>>,
    options: &ArtifactDocumentOptions,
) -> Option<(Vec<u8>, BundleAssets)> {
    let raw_index = files.get(INDEX_HTML)?;
    let raw_html = std::str::from_utf8(raw_index).ok()?;
    let index_html = render_artifact_index(raw_html, options);
    let mut assets = BTreeMap::new();
    for (path, bytes) in files {
        if path == INDEX_HTML {
            continue;
        }
        if let Ok(clean) = validate_rel_path(path) {
            assets.insert(
                clean.clone(),
                (guess_mime(&clean).to_owned(), bytes.clone()),
            );
        }
    }
    Some((index_html, assets))
}

pub fn render_artifact_index(raw_html: &str, options: &ArtifactDocumentOptions) -> Vec<u8> {
    let theme_str = match options.theme {
        Theme::Dark => "dark",
        Theme::Light => "light",
    };
    let platform_str = match options.platform {
        Platform::Desktop => "desktop",
        Platform::Mobile => "mobile",
    };
    let mut css_vars = String::new();
    for (name, value) in &options.style {
        if name.starts_with("--")
            && !name.contains([';', '{', '}', '<', '>'])
            && !value.contains([';', '{', '}', '<', '>'])
        {
            css_vars.push_str(name);
            css_vars.push(':');
            css_vars.push_str(value);
            css_vars.push(';');
        }
    }
    let boot = serde_json::json!({
        "theme": theme_str,
        "platform": platform_str,
        "state": options.initial_state,
        "rev": options.state_rev,
        "schemaVersion": options.state_schema_version,
        "pending": options.pending,
        "hasConflict": options.has_conflict,
    });
    let boot_json = escape_script_json(&boot.to_string());
    let head_snippet = format!(
        "<meta name=\"color-scheme\" content=\"{theme_str}\">\
         <style>@layer meh {{ :root {{ color-scheme: {theme_str}; {css_vars} }} \
         html, body {{ background: var(--meh-background, transparent); color: var(--meh-text, inherit); \
         font-family: -apple-system, BlinkMacSystemFont, \"Geist\", system-ui, sans-serif; }} }}</style>\
         <script>{ARTIFACT_PRELOAD_BEFORE}{boot_json}{ARTIFACT_PRELOAD_AFTER}</script>"
    );

    let lower = raw_html.to_ascii_lowercase();
    let injected = if let Some(pos) = lower.find("<head>") {
        let at = pos + "<head>".len();
        format!("{}{}{}", &raw_html[..at], head_snippet, &raw_html[at..])
    } else if let Some(pos) = lower.find("<head ") {
        if let Some(end) = raw_html[pos..].find('>') {
            let at = pos + end + 1;
            format!("{}{}{}", &raw_html[..at], head_snippet, &raw_html[at..])
        } else {
            format!("{head_snippet}{raw_html}")
        }
    } else if let Some(pos) = lower.find("<html") {
        if let Some(end) = raw_html[pos..].find('>') {
            let at = pos + end + 1;
            format!(
                "{}<head>{head_snippet}</head>{}",
                &raw_html[..at],
                &raw_html[at..]
            )
        } else {
            format!("{head_snippet}{raw_html}")
        }
    } else {
        format!("<!doctype html><html><head>{head_snippet}</head><body>{raw_html}</body></html>")
    };
    injected.into_bytes()
}

fn escape_script_json(raw: &str) -> String {
    raw.replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

const ARTIFACT_PRELOAD_BEFORE: &str = r#"(function(){
for (const k of ["RTCPeerConnection","webkitRTCPeerConnection","mozRTCPeerConnection","RTCDataChannel","WebTransport"]) {
  try { Object.defineProperty(window, k, { value: undefined, configurable: false, writable: false }); } catch (_) {}
}
const boot = "#;

const ARTIFACT_PRELOAD_AFTER: &str = r#";
const MAX_BRIDGE_BYTES = 524288;
const encoder = new TextEncoder();
const root = document.documentElement;
root.dataset.theme = boot.theme;
root.dataset.platform = boot.platform;

const { port1: port, port2: remotePort } = new MessageChannel();
parent.postMessage({ view: 1 }, "*", [remotePort]);
const postRaw = (req) => parent.postMessage({ request: JSON.stringify(req) }, "*");

const pendingCalls = new Map();
let lastId = 0;
let evalSeq = 0;
let curTheme = boot.theme;
const curPlatform = boot.platform;
let curState = (boot.state && typeof boot.state === "object" && !Array.isArray(boot.state)) ? boot.state : {};
let curRev = Number(boot.rev || 0);
let curSchema = Number(boot.schemaVersion || 1);
let curPending = Number(boot.pending || 0);
let curConflict = Boolean(boot.hasConflict);
const stateWatchers = new Set();
const contextWatchers = new Set();

const cloneObj = (v) => JSON.parse(JSON.stringify(v));
const isSafeKey = (k) => k !== "__proto__" && k !== "constructor" && k !== "prototype";
const hasActivation = () => navigator.userActivation?.isActive === true;

const notifyState = () => {
  const snap = cloneObj(curState);
  const info = { rev: curRev, schemaVersion: curSchema, pending: curPending, hasConflict: curConflict };
  for (const fn of stateWatchers) { try { fn(snap, info); } catch (_) {} }
};

const notifyContext = () => {
  const ctx = { theme: curTheme, platform: curPlatform };
  for (const fn of contextWatchers) { try { fn(ctx); } catch (_) {} }
};

const callHost = (method, makeReq, needsActivation) => new Promise((resolve, reject) => {
  if (needsActivation && !hasActivation()) {
    return reject(new Error("meh." + method + ": needs a click or a key"));
  }
  const id = ++lastId;
  const msg = makeReq(id);
  const raw = JSON.stringify(msg);
  if (encoder.encode(raw).length > MAX_BRIDGE_BYTES) {
    return reject(new Error("meh." + method + ": message is too large"));
  }
  pendingCalls.set(id, { resolve, reject });
  parent.postMessage({ request: raw }, "*");
});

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
    if (!hasB) {
      ops.push({ op: "delete", path: p });
    } else if (!hasA) {
      ops.push({ op: "set", path: p, value: after[k] });
    } else {
      const va = before[k];
      const vb = after[k];
      if (JSON.stringify(va) === JSON.stringify(vb)) continue;
      if (va && vb && typeof va === "object" && typeof vb === "object" && !Array.isArray(va) && !Array.isArray(vb)) {
        ops.push(...diffToOps(va, vb, p));
      } else {
        ops.push({ op: "set", path: p, value: vb });
      }
    }
  }
  return ops;
};

port.onmessage = ({ data }) => {
  let ev;
  try { ev = JSON.parse(data); } catch (_) { return; }
  if (!ev || typeof ev !== "object") return;
  if (ev.type === "state") {
    if (ev.state && typeof ev.state === "object" && !Array.isArray(ev.state)) curState = ev.state;
    curRev = Number(ev.rev || 0);
    curSchema = Number(ev.schema_version || curSchema);
    curPending = Number(ev.pending || 0);
    curConflict = Boolean(ev.has_conflict);
    notifyState();
  } else if (ev.type === "theme_changed") {
    curTheme = ev.theme;
    root.dataset.theme = curTheme;
    root.style.setProperty("color-scheme", curTheme);
    if (ev.style && typeof ev.style === "object") {
      for (const [k, v] of Object.entries(ev.style)) root.style.setProperty(k, String(v));
    }
    notifyContext();
  } else if (ev.type === "context_changed") {
    curTheme = ev.theme;
    root.dataset.theme = curTheme;
    notifyContext();
  } else if (ev.type === "resolved") {
    const call = pendingCalls.get(ev.id);
    pendingCalls.delete(ev.id);
    if (call) call.resolve(ev.result);
  } else if (ev.type === "rejected") {
    const call = pendingCalls.get(ev.id);
    pendingCalls.delete(ev.id);
    if (call) call.reject(new Error(ev.reason || "rejected"));
  } else if (ev.type === "eval" && typeof ev.eval_id === "string" && typeof ev.script === "string") {
    runEval(ev.eval_id, ev.script);
  } else if (ev.type === "topic_changed" && typeof ev.topic === "string") {
    lastTopicData.set(ev.topic, ev.data);
    const watchers = topicWatchers.get(ev.topic);
    if (watchers) {
      for (const fn of [...watchers]) {
        try { fn(cloneObj(ev.data)); } catch (_) {}
      }
    }
  }
};

const topicWatchers = new Map();
const lastTopicData = new Map();
const syncSubscriptions = () => {
  postRaw({ type: "subscribe", topics: [...topicWatchers.keys()] });
};

const runEval = (evalId, script) => {
  const key = "__meh_ev_" + (++evalSeq) + "_" + Math.random().toString(36).slice(2);
  let settled = false;
  const finish = (ok, value, error) => {
    if (settled) return;
    settled = true;
    try { delete window[key]; } catch (_) {}
    const msg = { type: "eval_result", eval_id: String(evalId), ok: Boolean(ok) };
    if (ok) {
      try {
        const json = JSON.stringify(value === undefined ? null : value);
        if (json === undefined) {
          msg.value = null;
        } else if (encoder.encode(json).length > 65536) {
          msg.ok = false;
          msg.error = "Eval result exceeds 64 KiB limit";
        } else {
          msg.value = JSON.parse(json);
        }
      } catch (e) {
        msg.ok = false;
        msg.error = "Eval result is not JSON-serializable: " + String(e?.message || e);
      }
    } else {
      msg.error = String(error || "Eval error").slice(0, 4096);
    }
    postRaw(msg);
  };
  const onSyntaxErr = (e) => {
    if (settled) return;
    e.stopImmediatePropagation?.();
    finish(false, null, e.message || String(e.error || "SyntaxError"));
  };
  Object.defineProperty(window, key, {
    configurable: true,
    enumerable: false,
    value: (promise) => {
      Promise.resolve(promise).then(
        (v) => finish(true, v, null),
        (err) => finish(false, null, err?.stack || err?.message || String(err))
      );
    },
  });
  const el = document.createElement("script");
  el.textContent = "(function(cb){delete window[" + JSON.stringify(key) + "];cb((async function(){\n" + String(script) + "\n})());})(window[" + JSON.stringify(key) + "]);";
  addEventListener("error", onSyntaxErr, true);
  try {
    (document.head || document.documentElement).appendChild(el);
  } catch (err) {
    finish(false, null, err?.message || String(err));
  } finally {
    removeEventListener("error", onSyntaxErr, true);
    try { el.remove(); } catch (_) {}
  }
  if (!settled && Object.prototype.hasOwnProperty.call(window, key)) {
    finish(false, null, "Script failed to parse");
  }
};

let diagCount = 0;
let diagSending = false;
const sendDiag = (message, source, line) => {
  if (diagSending || diagCount >= 20) return;
  diagSending = true;
  diagCount++;
  try {
    postRaw({
      type: "diagnostic",
      message: String(message || "Runtime error").slice(0, 4096),
      ...(source ? { source: String(source).slice(0, 256) } : {}),
      ...(typeof line === "number" && Number.isFinite(line) ? { line: Math.max(0, Math.floor(line)) } : {}),
    });
  } catch (_) {} finally { diagSending = false; }
};

addEventListener("error", (e) => sendDiag(e.message || String(e.error || "Error"), e.filename, e.lineno));
addEventListener("unhandledrejection", (e) => sendDiag(e.reason?.message || String(e.reason || "Unhandled rejection")));
addEventListener("securitypolicyviolation", (e) => sendDiag("CSP blocked " + e.effectiveDirective + " (" + (e.blockedURI || "inline") + ")", e.sourceFile, e.lineNumber));

addEventListener("pointerdown", ({ isPrimary }) => isPrimary && postRaw({ type: "pointer_down" }), { capture: true, passive: true });
const MODIFIER_KEY = /^(?:Shift|Control|Alt|Meta|CapsLock)$/;
const EDITING_KEY = /^(?:[acvxyz]|Insert|Delete|Backspace|Home|End|Arrow.+)$/i;
const REPORTED_KEY_UP = /^(?:Escape|i|Control|Meta)$/i;
const isTyping = () => {
  const f = document.activeElement;
  return f instanceof HTMLInputElement || f instanceof HTMLTextAreaElement || (f instanceof HTMLElement && f.isContentEditable);
};
addEventListener("keydown", (e) => {
  if (e.defaultPrevented || e.isComposing || MODIFIER_KEY.test(e.key)) return;
  const isShortcut = e.ctrlKey || e.metaKey || (e.altKey && !isTyping());
  const belongsToApp = isShortcut ? e.altKey || !EDITING_KEY.test(e.key) : e.key === "Escape" || e.key === "F11";
  if (!belongsToApp) return;
  e.preventDefault();
  postRaw({ type: "key_down", key: e.key, ctrl: e.ctrlKey, meta: e.metaKey, alt: e.altKey, shift: e.shiftKey });
});
addEventListener("keyup", ({ key }) => REPORTED_KEY_UP.test(key) && postRaw({ type: "key_up", key }), { capture: true });

const bytesToBase64 = (bytes) => {
  let bin = "";
  for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
  return btoa(bin);
};

const meh = {
  state: {
    get value() { return cloneObj(curState); },
    get pending() { return curPending; },
    get rev() { return curRev; },
    get hasConflict() { return curConflict; },
    async get() { return cloneObj(curState); },
    watch(fn) {
      if (typeof fn !== "function") return () => {};
      stateWatchers.add(fn);
      try { fn(cloneObj(curState), { rev: curRev, schemaVersion: curSchema, pending: curPending, hasConflict: curConflict }); } catch (_) {}
      return () => stateWatchers.delete(fn);
    },
    mutate(ops) {
      if (!Array.isArray(ops) || ops.length === 0) return Promise.resolve();
      const prevState = cloneObj(curState);
      const prevPending = curPending;
      const req = callHost("state.mutate", (id) => ({ type: "state_mutate", id, ops }), false);
      curState = applyLocalOps(curState, ops);
      curPending += 1;
      notifyState();
      return req.catch((err) => {
        curState = prevState;
        curPending = prevPending;
        notifyState();
        throw err;
      });
    },
    change(fn) {
      if (typeof fn !== "function") return Promise.reject(new Error("change requires a function"));
      const before = cloneObj(curState);
      const draft = cloneObj(curState);
      fn(draft);
      const ops = diffToOps(before, draft, []);
      if (ops.length === 0) return Promise.resolve();
      return meh.state.mutate(ops);
    },
  },
  send(value, options) {
    const label = options && typeof options.label === "string" && options.label.trim() ? options.label.trim() : null;
    const body = typeof value === "string" ? value : JSON.stringify(value, null, 2);
    const text = label ? label + "\n\n" + body : body;
    return callHost("send", (id) => ({ type: "send", id, text }), true);
  },
  copy(text) {
    return callHost("copy", (id) => ({ type: "copy", id, text: String(text) }), true);
  },
  async download(data, name) {
    const blob = data instanceof Blob ? data : new Blob([typeof data === "string" ? data : JSON.stringify(data, null, 2)], { type: "application/octet-stream" });
    const buf = new Uint8Array(await blob.arrayBuffer());
    return callHost("download", (id) => ({
      type: "download",
      id,
      name: String(name || "artifact-export.txt"),
      mime: blob.type || "application/octet-stream",
      data_base64: bytesToBase64(buf),
    }), true);
  },
  get theme() { return curTheme; },
  get platform() { return curPlatform; },
  on_context(fn) {
    if (typeof fn !== "function") return () => {};
    contextWatchers.add(fn);
    try { fn({ theme: curTheme, platform: curPlatform }); } catch (_) {}
    return () => contextWatchers.delete(fn);
  },
  query(topic, filter) {
    return callHost("query", (id) => ({ type: "query", id, topic: String(topic || ""), filter: filter ?? null }), false);
  },
  context() { return meh.query("context"); },
  devices() { return meh.query("devices"); },
  profiles() { return meh.query("profiles"); },
  projects() { return meh.query("projects"); },
  spaces() { return meh.query("spaces"); },
  threads(filter) { return meh.query("threads", filter); },
  prs(filter) { return meh.query("prs", filter); },
  artifacts(filter) { return meh.query("artifacts", filter); },
  automations() { return meh.query("automations"); },
  subscribe(topic, fn) {
    const key = String(topic || "");
    if (!key || typeof fn !== "function") return () => {};
    let set = topicWatchers.get(key);
    const isNewTopic = !set;
    if (!set) {
      set = new Set();
      topicWatchers.set(key, set);
    }
    set.add(fn);
    if (isNewTopic) {
      syncSubscriptions();
    } else if (lastTopicData.has(key)) {
      const cached = lastTopicData.get(key);
      queueMicrotask(() => {
        if (set.has(fn)) {
          try { fn(cloneObj(cached)); } catch (_) {}
        }
      });
    }
    return () => {
      const cur = topicWatchers.get(key);
      if (!cur) return;
      cur.delete(fn);
      if (cur.size === 0) {
        topicWatchers.delete(key);
        lastTopicData.delete(key);
        syncSubscriptions();
      }
    };
  },
  openThread(threadId) {
    return callHost("openThread", (id) => ({ type: "open_thread", id, thread: String(threadId || "") }), true);
  },
  openArtifact(artifactId) {
    return callHost("openArtifact", (id) => ({ type: "open_artifact", id, artifact: String(artifactId || "") }), true);
  },
  openFile(path, options) {
    const line = options && typeof options.line === "number" && Number.isFinite(options.line) && options.line >= 1 ? Math.floor(options.line) : null;
    return callHost("openFile", (id) => ({ type: "open_file", id, path: String(path || ""), ...(line ? { line } : {}) }), true);
  },
  toast(message) {
    return callHost("toast", (id) => ({ type: "toast", id, message: String(message || "") }), true);
  },
};
Object.defineProperty(window, "meh", { value: Object.freeze(meh), configurable: false, writable: false });
})();"#;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bundle_serves_index_once_allows_sibling_subresources_and_blocks_document_nav() {
        let mut store = ArtifactBundleStore::new();
        let files = BTreeMap::from([
            (
                INDEX_HTML.to_owned(),
                b"<!doctype html><html><head></head><body><script type=\"module\" src=\"./src/my%20app.js\"></script></body></html>".to_vec(),
            ),
            ("src/my app.js".to_owned(), b"export const ok = 1;".to_vec()),
            ("other.html".to_owned(), b"<h1>sibling</h1>".to_vec()),
            ("data.json".to_owned(), b"{\"x\":1}".to_vec()),
        ]);
        let opts = ArtifactDocumentOptions {
            theme: Theme::Dark,
            platform: Platform::Desktop,
            style: BTreeMap::from([("--meh-background".into(), "#191a1d".into())]),
            initial_state: json!({"layer": "deposits"}),
            state_rev: 3,
            state_schema_version: 1,
            pending: 0,
            has_conflict: false,
        };
        let (index_html, assets) = prepare_bundle_assets(&files, &opts).unwrap();
        let entry = store.register(1, "meh-app://frame", index_html, assets);
        let token = entry.split_once('/').unwrap().0.to_owned();

        let first_index = store.serve(&format!("/{token}/index.html"), true).unwrap();
        assert_eq!(first_index.mime, "text/html; charset=utf-8");
        assert!(first_index.csp.contains("sandbox allow-scripts"));
        assert!(first_index.csp.contains("worker-src 'none'"));
        assert!(
            first_index
                .csp
                .contains(&format!("connect-src meh-app://frame/{token}/"))
        );
        let rendered = String::from_utf8(first_index.body).unwrap();
        assert!(rendered.contains("RTCPeerConnection"));
        assert!(rendered.contains("\"deposits\""));

        assert!(store.serve(&format!("/{token}/index.html"), true).is_none());

        let js_first = store
            .serve(&format!("/{token}/src/my%20app.js"), false)
            .unwrap();
        assert_eq!(js_first.mime, "text/javascript; charset=utf-8");
        assert!(js_first.csp.contains("sandbox allow-scripts"));
        let js_second = store
            .serve(&format!("/{token}/src/my%20app.js"), false)
            .unwrap();
        assert_eq!(js_second.body, b"export const ok = 1;");

        assert!(store.serve(&format!("/{token}/other.html"), true).is_none());
        assert!(
            store
                .serve(&format!("/{token}/../secret.txt"), false)
                .is_none()
        );
        assert!(
            store
                .serve(&format!("/{token}/%2e%2e/secret.txt"), false)
                .is_none()
        );

        let json_res = store
            .serve(&format!("/{token}/data.json?v=1"), false)
            .unwrap();
        assert_eq!(json_res.mime, "application/json; charset=utf-8");

        store.revoke(1);
        assert!(store.serve(&format!("/{token}/data.json"), false).is_none());
    }
}
