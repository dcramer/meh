use crate::{
    artifact::{INDEX_HTML, guess_mime, validate_rel_path},
    event::{PrState, PrStatus},
    id::{ArtifactId, AutomationId, DeviceId, ProfileId, ProjectId, SpaceId, ThreadId},
    pr::Size as PrSize,
    ui::{
        artifact::{
            ArtifactAutomationStatus, ArtifactAutomationView, ArtifactContextView,
            ArtifactDeviceLoadView, ArtifactDeviceStatus, ArtifactDeviceView, ArtifactIdentityView,
            ArtifactOwnerView, ArtifactPrView, ArtifactProfileView, ArtifactProjectView,
            ArtifactQuotaView, ArtifactScopeView, ArtifactSpaceView, ArtifactSummaryView,
            ArtifactThreadPrView, ArtifactThreadState, ArtifactThreadView,
        },
        html_page::{Platform, Theme},
    },
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub type BundleAssets = BTreeMap<String, (String, Vec<u8>)>;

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
    pub view_state: Option<Value>,
    pub check_fixtures: Option<Value>,
}

pub fn bundle_csp(origin: &str, token: &str) -> String {
    let base = format!("{}/{}/", origin.trim_end_matches('/'), token);
    format!(
        "sandbox allow-scripts allow-forms; default-src 'none'; \
         script-src 'unsafe-inline' 'wasm-unsafe-eval' {base}; \
         style-src 'unsafe-inline' {base}; img-src data: blob: {base}; \
         media-src data: blob: {base}; font-src data: {base}; connect-src {base}; \
         worker-src 'none'; frame-src 'none'; object-src 'none'; base-uri 'none'; \
         form-action 'none'"
    )
}

pub fn sample_check_fixtures(
    artifact_id: &str,
    artifact_name: &str,
    scope_kind: &str,
    scope_id: &str,
    version: u64,
) -> Value {
    let now_ms: u64 = 1_767_000_000_000;
    let device_id = DeviceId::made_at(1);
    let profile_id = ProfileId::made_at(2);
    let default_project = ProjectId::made_at(3);
    let default_space = SpaceId::made_at(4);
    let default_thread = ThreadId::made_at(5);
    let second_thread = ThreadId::made_at(6);
    let automation_id = AutomationId::made_at(7);
    let parsed_artifact_id = artifact_id
        .parse::<ArtifactId>()
        .unwrap_or_else(|_| ArtifactId::made_at(8));

    let (scope, thread_id, space_id, project_id) = match scope_kind {
        "project" => {
            let pid = scope_id.parse::<ProjectId>().unwrap_or(default_project);
            (
                ArtifactScopeView::Project { id: pid },
                None,
                None,
                Some(pid),
            )
        }
        "space" => {
            let sid = scope_id.parse::<SpaceId>().unwrap_or(default_space);
            (
                ArtifactScopeView::Space { id: sid },
                Some(default_thread),
                Some(sid),
                Some(default_project),
            )
        }
        _ => {
            let tid = scope_id.parse::<ThreadId>().unwrap_or(default_thread);
            (
                ArtifactScopeView::Thread { id: tid },
                Some(tid),
                None,
                Some(default_project),
            )
        }
    };
    let effective_project = project_id.unwrap_or(default_project);
    let effective_space = space_id.unwrap_or(default_space);
    let effective_thread = thread_id.unwrap_or(default_thread);

    let context = ArtifactContextView {
        artifact: ArtifactIdentityView {
            id: parsed_artifact_id,
            name: artifact_name.to_owned(),
            icon: Some("layout-grid".to_owned()),
            version,
            scope,
            has_errors: false,
        },
        thread_id,
        space_id,
        project_id,
    };
    let devices = vec![ArtifactDeviceView {
        id: device_id,
        name: "workstation".to_owned(),
        status: ArtifactDeviceStatus::Online,
        is_online: true,
        seen_ms: Some(now_ms),
        system: "linux".to_owned(),
        machine: Some("x86_64".to_owned()),
        tags: vec!["linux".to_owned(), "x86-64".to_owned()],
        problems_count: 0,
        load: Some(ArtifactDeviceLoadView {
            cores: 8,
            cpu_percent: 28,
            average: 1.4,
            memory_used_bytes: 12_884_901_888,
            memory_total_bytes: 34_359_738_368,
            disk_used_bytes: 120_000_000_000,
            disk_total_bytes: 500_000_000_000,
            most_turns: 4,
        }),
    }];
    let profiles = vec![ArtifactProfileView {
        id: profile_id,
        name: "Primary".to_owned(),
        harness: "sample".to_owned(),
        group: None,
        needs_sign_in: false,
        quotas: vec![ArtifactQuotaView {
            limit: "weekly".to_owned(),
            name: "Weekly".to_owned(),
            window: "week".to_owned(),
            used_percent: 26.0,
            left_percent: Some(74.0),
            resets_at_ms: Some(now_ms + 86_400_000),
            as_of_ms: now_ms,
        }],
    }];
    let projects = vec![ArtifactProjectView {
        id: effective_project,
        name: "sample-project".to_owned(),
        group: None,
        remote: Some("https://github.com/example/sample-project".to_owned()),
        is_for_chats: false,
        is_folder: false,
        devices: vec![device_id],
    }];
    let spaces = vec![ArtifactSpaceView {
        id: effective_space,
        name: "Sample Space".to_owned(),
        group: None,
        thread_id: effective_thread,
        owner_device_id: device_id,
        linked_projects: vec![effective_project],
        has_begun: true,
        unavailable: false,
    }];
    let threads = vec![
        ArtifactThreadView {
            id: effective_thread,
            title: "Sample active thread".to_owned(),
            state: ArtifactThreadState::Working,
            project: Some(effective_project),
            space: space_id,
            device: device_id,
            profile: profile_id,
            model: "sample-model".to_owned(),
            parent: None,
            pinned: false,
            unread: false,
            archived: false,
            is_sandboxed: false,
            updated_at_ms: now_ms,
            pr: Some(ArtifactThreadPrView {
                number: 42,
                title: "Sample pull request".to_owned(),
                state: PrState::Open,
                url: "https://github.com/example/sample-project/pull/42".to_owned(),
            }),
        },
        ArtifactThreadView {
            id: second_thread,
            title: "Sample finished thread".to_owned(),
            state: ArtifactThreadState::Quiet,
            project: Some(effective_project),
            space: space_id,
            device: device_id,
            profile: profile_id,
            model: "sample-model".to_owned(),
            parent: None,
            pinned: false,
            unread: true,
            archived: false,
            is_sandboxed: false,
            updated_at_ms: now_ms - 300_000,
            pr: None,
        },
    ];
    let prs = vec![ArtifactPrView {
        id: "sample-project#42".to_owned(),
        number: 42,
        title: "Sample pull request".to_owned(),
        url: "https://github.com/example/sample-project/pull/42".to_owned(),
        state: PrState::Open,
        status: Some(PrStatus::Ready),
        size: Some(PrSize {
            added: 120,
            removed: 34,
            files: 5,
        }),
    }];
    let artifacts = vec![ArtifactSummaryView {
        id: parsed_artifact_id,
        name: artifact_name.to_owned(),
        icon: Some("layout-grid".to_owned()),
        scope,
        version,
        updated_at_ms: now_ms,
        has_errors: false,
        archived: false,
        pinned: false,
    }];
    let automations = vec![ArtifactAutomationView {
        id: automation_id,
        name: "Sample scheduled check".to_owned(),
        enabled: true,
        owner: ArtifactOwnerView::Project {
            id: effective_project,
        },
        last_status: Some(ArtifactAutomationStatus::Reported),
        last_started_at_ms: Some(now_ms - 3_600_000),
        next_run_ms: Some(now_ms + 3_600_000),
        consecutive_failures: 0,
        findings_count: 1,
    }];
    json!({
        "context": context,
        "devices": devices,
        "profiles": profiles,
        "projects": projects,
        "spaces": spaces,
        "threads": threads,
        "prs": prs,
        "artifacts": artifacts,
        "automations": automations,
    })
}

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
        "viewState": options.view_state,
        "checkFixtures": options.check_fixtures,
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
const MAX_BRIDGE_BYTES = 6291456;
const MAX_VIEW_STATE_BYTES = 32768;
const encoder = new TextEncoder();
const root = document.documentElement;
root.dataset.theme = boot.theme;
root.dataset.platform = boot.platform;

const checkFixtures = (boot.checkFixtures && typeof boot.checkFixtures === "object") ? boot.checkFixtures : null;
const isCheckMode = checkFixtures !== null;
const { port1: port, port2: remotePort } = new MessageChannel();
if (!isCheckMode) {
  parent.postMessage({ view: 1 }, "*", [remotePort]);
  let readySent = false;
  const sendReady = () => {
    if (readySent) return;
    readySent = true;
    parent.postMessage({ ready: 1 }, "*");
  };
  const scheduleReady = () => requestAnimationFrame(() => requestAnimationFrame(sendReady));
  if (document.readyState === "complete") scheduleReady();
  else window.addEventListener("load", scheduleReady, { once: true });
}
const postRaw = (req) => {
  if (!isCheckMode) parent.postMessage({ request: JSON.stringify(req) }, "*");
};

const pendingCalls = new Map();
let lastId = 0;
let evalSeq = 0;
let curTheme = boot.theme;
const curPlatform = boot.platform;
let curState = (boot.state && typeof boot.state === "object" && !Array.isArray(boot.state)) ? boot.state : {};
let curViewState = (boot.viewState !== undefined && boot.viewState !== null) ? boot.viewState : null;
let curRev = Number(boot.rev || 0);
let curSchema = Number(boot.schemaVersion || 1);
let curPending = Number(boot.pending || 0);
let curConflict = Boolean(boot.hasConflict);
const stateWatchers = new Set();
const contextWatchers = new Set();

const cloneObj = (v) => JSON.parse(JSON.stringify(v));
const isSafeKey = (k) => k !== "__proto__" && k !== "constructor" && k !== "prototype";
const hasActivation = () => isCheckMode || navigator.userActivation?.isActive === true;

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
  if (isCheckMode) {
    if (msg.type === "query") {
      const topic = String(msg.topic || "");
      const val = Object.prototype.hasOwnProperty.call(checkFixtures, topic) ? checkFixtures[topic] : [];
      return resolve(cloneObj(val));
    }
    if (msg.type === "send") return resolve({ sent: false, preview: true });
    return resolve(undefined);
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
  } else if (ev.type === "view_state") {
    curViewState = (ev.state !== undefined && ev.state !== null) ? ev.state : null;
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
  const chunk = 8192;
  for (let i = 0; i < bytes.length; i += chunk) {
    bin += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(bin);
};

let viewTimer = null;
let viewDirty = false;
let lastViewSentAt = 0;
const flushViewState = () => {
  if (viewTimer !== null) {
    clearTimeout(viewTimer);
    viewTimer = null;
  }
  if (!viewDirty || isCheckMode) return;
  viewDirty = false;
  lastViewSentAt = Date.now();
  postRaw({ type: "view_state", state: curViewState });
};
if (!isCheckMode) {
  window.addEventListener("pagehide", flushViewState);
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") flushViewState();
  });
}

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
      if (isCheckMode) {
        curState = applyLocalOps(curState, ops);
        curRev += 1;
        notifyState();
        return Promise.resolve(cloneObj(curState));
      }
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
  view: {
    get() {
      return curViewState === null ? null : cloneObj(curViewState);
    },
    set(value) {
      const next = value === undefined ? null : value;
      const serialized = JSON.stringify(next);
      if (serialized === undefined) return;
      if (encoder.encode(serialized).length > MAX_VIEW_STATE_BYTES) {
        throw new Error("meh.view.set: view state exceeds 32 KiB limit");
      }
      curViewState = JSON.parse(serialized);
      if (!isCheckMode) {
        viewDirty = true;
        const elapsed = Date.now() - lastViewSentAt;
        if (elapsed >= 120) {
          flushViewState();
        } else if (viewTimer === null) {
          viewTimer = setTimeout(flushViewState, 120 - elapsed);
        }
      }
    },
  },
  send(value, options) {
    const isStr = typeof value === "string";
    const label = !isStr && options && typeof options.label === "string" && options.label.trim() ? options.label.trim() : null;
    const body = isStr ? value : JSON.stringify(value, null, 2);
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
    if (isCheckMode) {
      const val = Object.prototype.hasOwnProperty.call(checkFixtures, key) ? checkFixtures[key] : [];
      queueMicrotask(() => {
        if (set.has(fn)) {
          try { fn(cloneObj(val)); } catch (_) {}
        }
      });
    } else if (isNewTopic) {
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
  openLink(url) {
    return callHost("openLink", (id) => ({ type: "open_link", id, url: String(url || "") }), true);
  },
  toast(message) {
    return callHost("toast", (id) => ({ type: "toast", id, message: String(message || "") }), true);
  },
};
Object.defineProperty(window, "meh", { value: Object.freeze(meh), configurable: false, writable: false });
})();"#;

#[cfg(test)]
mod tests {
    use super::{ARTIFACT_PRELOAD_AFTER, ARTIFACT_PRELOAD_BEFORE};
    use std::process::Command;

    #[test]
    fn meh_send_ignores_label_for_string_and_keeps_label_for_object() {
        let boot = r#"{"theme":"dark","platform":"desktop","state":{},"rev":0,"schemaVersion":1,"pending":0,"hasConflict":false,"viewState":null,"checkFixtures":null}"#;
        let script = format!(
            r#"
const sends = [];
let hostPort = null;
const root = {{
  dataset: {{}},
  style: {{ setProperty() {{}} }},
}};
globalThis.window = globalThis;
globalThis.document = {{
  documentElement: root,
  readyState: "loading",
  addEventListener() {{}},
}};
Object.defineProperty(globalThis, "navigator", {{
  value: {{ userActivation: {{ isActive: true }} }},
  configurable: true,
}});
globalThis.addEventListener = () => {{}};
globalThis.removeEventListener = () => {{}};
globalThis.requestAnimationFrame = () => {{}};
globalThis.parent = {{
  postMessage(msg, _origin, ports) {{
    if (ports && ports[0]) hostPort = ports[0];
    if (msg && typeof msg.request === "string") {{
      const req = JSON.parse(msg.request);
      if (req.type === "send") {{
        sends.push(req.text);
        hostPort.postMessage(JSON.stringify({{ type: "resolved", id: req.id, result: null }}));
      }}
    }}
  }},
}};
{ARTIFACT_PRELOAD_BEFORE}{boot}{ARTIFACT_PRELOAD_AFTER}
(async () => {{
  await window.meh.send("Sync from my latest save", {{ label: "Sync from latest save" }});
  await window.meh.send({{ save: 42 }}, {{ label: "Sync from latest save" }});
  await window.meh.send({{ save: 7 }});
  process.stdout.write(JSON.stringify(sends));
  process.exit(0);
}})().catch((err) => {{
  console.error(err);
  process.exit(1);
}});
"#
        );
        let output = Command::new("node")
            .arg("-e")
            .arg(&script)
            .output()
            .expect("node must run artifact bridge test");
        assert!(
            output.status.success(),
            "node failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let sends: Vec<String> =
            serde_json::from_slice(&output.stdout).expect("valid JSON output from node");
        assert_eq!(
            sends,
            vec![
                "Sync from my latest save".to_owned(),
                "Sync from latest save\n\n{\n  \"save\": 42\n}".to_owned(),
                "{\n  \"save\": 7\n}".to_owned(),
            ]
        );
    }
}
