use crate::{
    artifact_bundle::{
        ArtifactBundleStore, ArtifactDocumentOptions, BundleResponse, prepare_bundle_assets,
    },
    conversation::View,
    crashes::Crashes,
    files::safe,
    html_page::{FrameCommand, FrameEvent},
    theme::ThemePalette,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_link::api::living_artifacts::ClientEvalReply;
use meh_proto::{
    id::{DeviceId, LivingArtifactId},
    living_artifact::{LivingArtifactSummary, StateOp},
    ui::{
        artifact::{
            ArtifactEvent, ArtifactRequest, MAX_ARTIFACT_DOWNLOAD_BYTES,
            MAX_ARTIFACT_EVAL_RESULT_BYTES, MAX_ARTIFACT_PENDING_REQUESTS,
        },
        html_page::{NO_USER_ACTIVATION, Platform, sanitize_prompt},
    },
};
use rand::RngExt as _;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

const MAX_RELOADS: u8 = 1;
const KEEPS_CRASHING: &str = "It keeps crashing";
const KEEPS_LEAVING: &str = "It went to another address, so meh closed it";
const TOO_MANY_PENDING: &str = "It already waits for too much";
const NOT_SHOWN: &str = "The artifact isn't shown";
const COVERED: &str = "Something is open over the artifact";
const BLOCKED_DURING_EVAL: &str = "Disabled while agent inspection is running";
const SEND_COOLDOWN_MS: u128 = 500;
const DIAG_DEDUP_LIMIT: usize = 16;

static NEXT_ARTIFACT_DOCUMENT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactKey {
    pub gateway: DeviceId,
    pub artifact: LivingArtifactId,
    pub version: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArtifactRequestRef {
    pub document: u64,
    pub id: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ArtifactAction {
    StateMutate {
        request: ArtifactRequestRef,
        artifact: LivingArtifactId,
        ops: Vec<StateOp>,
    },
    PrefillComposer {
        request: ArtifactRequestRef,
        artifact: LivingArtifactId,
        name: String,
        text: String,
    },
    Copy {
        request: ArtifactRequestRef,
        text: String,
    },
    Download {
        request: ArtifactRequestRef,
        name: String,
        mime: String,
        bytes: Vec<u8>,
    },
    ReportDiagnostic {
        artifact: LivingArtifactId,
        version: u64,
        message: String,
        source: Option<String>,
        line: Option<u32>,
    },
    EvalFinished {
        eval_id: String,
        reply: ClientEvalReply,
    },
    KeyDown {
        key: String,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
    },
    KeyUp(String),
    PointerDown,
    CoverPressed,
    Loaded,
}

#[derive(Clone, Debug)]
pub struct ArtifactViewInput {
    pub gateway: DeviceId,
    pub summary: LivingArtifactSummary,
    pub files: BTreeMap<String, Vec<u8>>,
    pub state: Value,
    pub state_rev: u64,
    pub state_schema_version: u32,
    pub pending: usize,
    pub has_conflict: bool,
}

struct LoadedArtifact {
    key: ArtifactKey,
    summary: LivingArtifactSummary,
    files: BTreeMap<String, Vec<u8>>,
    state: Value,
    state_rev: u64,
    state_schema_version: u32,
    pending_count: usize,
    has_conflict: bool,
    document: u64,
    has_loaded: bool,
    loads: u8,
    pending_requests: BTreeSet<u64>,
    last_send: Option<Instant>,
    reported_diagnostics: BTreeSet<String>,
}

#[derive(Clone, Default)]
pub struct ArtifactBundleServer(Arc<Mutex<ArtifactBundleStore>>);

impl ArtifactBundleServer {
    pub fn serve(&self, path: &str, is_document_navigation: bool) -> Option<BundleResponse> {
        let mut store = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        store.serve(path, is_document_navigation)
    }
}

pub struct ArtifactHost<V> {
    view: V,
    origin: String,
    platform: Platform,
    token: String,
    server: ArtifactBundleServer,
    is_ready: bool,
    paused: bool,
    is_covered: bool,
    look: Option<ThemePalette>,
    look_dirty: bool,
    state_dirty: bool,
    reload_pending: bool,
    crashes: Crashes,
    loaded: Option<LoadedArtifact>,
    closed: Option<(ArtifactKey, &'static str)>,
    in_eval: Option<(u64, String)>,
}

impl<V: View> ArtifactHost<V> {
    pub fn new(view: V, origin: String, platform: Platform) -> Self {
        let token = format!("{:032x}", rand::rng().random::<u128>());
        Self {
            view,
            origin,
            platform,
            token,
            server: ArtifactBundleServer::default(),
            is_ready: false,
            paused: false,
            is_covered: false,
            look: None,
            look_dirty: false,
            state_dirty: false,
            reload_pending: false,
            crashes: Crashes::default(),
            loaded: None,
            closed: None,
            in_eval: None,
        }
    }

    pub fn view(&self) -> &V {
        &self.view
    }

    pub fn server(&self) -> ArtifactBundleServer {
        self.server.clone()
    }

    pub fn key(&self) -> Option<&ArtifactKey> {
        self.loaded
            .as_ref()
            .map(|l| &l.key)
            .or_else(|| self.closed.as_ref().map(|(k, _)| k))
    }

    pub fn closed_reason(&self) -> Option<&'static str> {
        self.closed.as_ref().map(|(_, why)| *why)
    }

    pub fn problem(&self) -> Option<&'static str> {
        self.closed_reason()
    }

    pub fn is_visible(&self) -> bool {
        self.loaded.as_ref().is_some_and(|loaded| loaded.has_loaded) && self.closed.is_none()
    }

    pub fn active_eval_id(&self) -> Option<&str> {
        self.in_eval.as_ref().map(|(_, id)| id.as_str())
    }

    pub fn start_eval(&mut self, eval_id: String, script: String) -> Result<(), &'static str> {
        if self.paused || !self.is_visible() {
            return Err("frame is not visible");
        }
        if self.in_eval.is_some() {
            return Err("another evaluation is already running");
        }
        let document = self.loaded.as_ref().ok_or("no loaded artifact")?.document;
        self.in_eval = Some((document, eval_id.clone()));
        self.post_now(&ArtifactEvent::Eval { eval_id, script });
        Ok(())
    }

    pub fn cancel_eval(&mut self) -> Option<String> {
        self.in_eval.take().map(|(_, id)| id)
    }

    pub fn reset_for_recreate(&mut self) {
        self.is_ready = false;
        self.in_eval = None;
        self.closed = None;
        self.crashes.clear();
        if let Some(loaded) = &mut self.loaded {
            loaded.has_loaded = false;
            loaded.document = 0;
            loaded.loads = 0;
            loaded.pending_requests.clear();
        }
        let mut store = self.server.0.lock().unwrap_or_else(PoisonError::into_inner);
        store.clear();
    }

    pub fn set_covered(&mut self, is_covered: bool) {
        if self.is_covered != is_covered {
            self.is_covered = is_covered;
            self.send(&FrameCommand::SetCovered { is_covered });
        }
    }

    pub fn pause(&mut self) {
        self.paused = true;
    }

    pub fn resume(&mut self) {
        if !self.paused {
            return;
        }
        self.paused = false;
        if std::mem::take(&mut self.look_dirty) {
            self.send_theme();
            if let Some(look) = self.look {
                self.post_now(&ArtifactEvent::ThemeChanged {
                    theme: look.page_theme(),
                    style: look.page_style(),
                });
            }
        }
        if std::mem::take(&mut self.reload_pending)
            || self.loaded.as_ref().is_some_and(|l| l.document == 0)
        {
            self.load();
            return;
        }
        if std::mem::take(&mut self.state_dirty) {
            self.post_current_state();
        }
    }

    pub fn set_look(&mut self, look: &ThemePalette) {
        if self.look.as_ref() == Some(look) {
            return;
        }
        self.look = Some(*look);
        if self.paused {
            self.look_dirty = true;
            return;
        }
        self.send_theme();
        self.post_now(&ArtifactEvent::ThemeChanged {
            theme: look.page_theme(),
            style: look.page_style(),
        });
        if std::mem::take(&mut self.reload_pending)
            || self.loaded.as_ref().is_some_and(|l| l.document == 0)
        {
            self.load();
        }
    }

    pub fn show(&mut self, input: ArtifactViewInput) {
        let key = ArtifactKey {
            gateway: input.gateway,
            artifact: input.summary.id,
            version: input.summary.latest_version,
        };
        if self.closed.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        if let Some(loaded) = &mut self.loaded
            && loaded.key == key
        {
            let changed = loaded.state != input.state
                || loaded.state_rev != input.state_rev
                || loaded.state_schema_version != input.state_schema_version
                || loaded.pending_count != input.pending
                || loaded.has_conflict != input.has_conflict;
            loaded.summary = input.summary;
            loaded.state = input.state;
            loaded.state_rev = input.state_rev;
            loaded.state_schema_version = input.state_schema_version;
            loaded.pending_count = input.pending;
            loaded.has_conflict = input.has_conflict;
            if changed {
                if self.paused {
                    self.state_dirty = true;
                } else {
                    self.post_current_state();
                }
            }
            return;
        }

        self.unload();
        self.loaded = Some(LoadedArtifact {
            key,
            summary: input.summary,
            files: input.files,
            state: input.state,
            state_rev: input.state_rev,
            state_schema_version: input.state_schema_version,
            pending_count: input.pending,
            has_conflict: input.has_conflict,
            document: 0,
            has_loaded: false,
            loads: 0,
            pending_requests: BTreeSet::new(),
            last_send: None,
            reported_diagnostics: BTreeSet::new(),
        });
        self.load();
    }

    pub fn reload(&mut self) {
        self.closed = None;
        self.crashes.clear();
        if let Some(loaded) = &mut self.loaded {
            loaded.loads = 0;
            loaded.reported_diagnostics.clear();
        }
        self.load();
    }

    pub fn crashed(&mut self) {
        self.is_ready = false;
        self.in_eval = None;
        self.crashes.add();
        if let Some(loaded) = &mut self.loaded {
            loaded.has_loaded = false;
            loaded.loads = 0;
        }
        if self.crashes.are_too_many() {
            self.close(KEEPS_CRASHING);
        }
        self.view.reload();
    }

    pub fn unload(&mut self) {
        self.closed = None;
        self.in_eval = None;
        self.crashes.clear();
        self.reload_pending = false;
        self.state_dirty = false;
        let Some(loaded) = self.loaded.take() else {
            return;
        };
        let mut store = self.server.0.lock().unwrap_or_else(PoisonError::into_inner);
        store.clear();
        drop(store);
        if loaded.document != 0 && std::mem::take(&mut self.is_ready) {
            self.view.reload();
        }
    }

    pub fn focus(&self) {
        self.send(&FrameCommand::Focus);
    }

    pub fn update_state(
        &mut self,
        state: Value,
        state_rev: u64,
        state_schema_version: u32,
        pending: usize,
        has_conflict: bool,
    ) {
        let Some(loaded) = &mut self.loaded else {
            return;
        };
        let changed = loaded.state != state
            || loaded.state_rev != state_rev
            || loaded.state_schema_version != state_schema_version
            || loaded.pending_count != pending
            || loaded.has_conflict != has_conflict;
        loaded.state = state;
        loaded.state_rev = state_rev;
        loaded.state_schema_version = state_schema_version;
        loaded.pending_count = pending;
        loaded.has_conflict = has_conflict;
        if changed {
            if self.paused {
                self.state_dirty = true;
            } else {
                self.post_current_state();
            }
        }
    }

    pub fn resolve(&mut self, request: ArtifactRequestRef, result: Option<Value>) {
        let Some(loaded) = &mut self.loaded else {
            return;
        };
        if loaded.document != request.document {
            return;
        }
        loaded.pending_requests.remove(&request.id);
        self.post_now(&ArtifactEvent::Resolved {
            id: request.id,
            result,
        });
    }

    pub fn reject(&mut self, request: ArtifactRequestRef, reason: impl Into<String>) {
        let Some(loaded) = &mut self.loaded else {
            return;
        };
        if loaded.document != request.document {
            return;
        }
        loaded.pending_requests.remove(&request.id);
        self.post_now(&ArtifactEvent::Rejected {
            id: request.id,
            reason: reason.into(),
        });
        self.post_current_state();
    }

    pub fn handle_message(&mut self, message: &Value) -> Option<ArtifactAction> {
        if message["type"] == "ready" {
            self.is_ready = true;
            self.send(&FrameCommand::Start { token: &self.token });
            self.send_theme();
            if self.is_covered {
                self.send(&FrameCommand::SetCovered { is_covered: true });
            }
            self.load();
            return None;
        }
        if message["token"].as_str() != Some(self.token.as_str()) {
            return None;
        }
        let event: FrameEvent = serde_json::from_value(message.clone()).ok()?;
        match event {
            FrameEvent::CoverPressed => Some(ArtifactAction::CoverPressed),
            FrameEvent::Loaded { document } => {
                let loaded = self.loaded.as_mut().filter(|l| l.document == document)?;
                loaded.has_loaded = true;
                self.post_current_state();
                Some(ArtifactAction::Loaded)
            }
            FrameEvent::NavigatedAway { document } => {
                let loaded = self.loaded.as_mut().filter(|l| l.document == document)?;
                if loaded.loads > MAX_RELOADS {
                    self.close(KEEPS_LEAVING);
                } else {
                    self.load();
                }
                None
            }
            FrameEvent::Message {
                document,
                message,
                user_activation,
            } => {
                if self.loaded.as_ref().is_none_or(|l| l.document != document) {
                    return None;
                }
                self.handle_request(&message, user_activation)
            }
        }
    }

    fn handle_request(&mut self, raw: &str, has_activation: bool) -> Option<ArtifactAction> {
        let request = match ArtifactRequest::parse(raw) {
            Ok(req) => req,
            Err(reason) => {
                if let Some(id) = ArtifactRequest::id_of(raw) {
                    self.post_now(&ArtifactEvent::Rejected { id, reason });
                }
                return None;
            }
        };

        if let ArtifactRequest::EvalResult {
            eval_id,
            ok,
            value,
            error,
        } = request
        {
            let expected_doc = self.loaded.as_ref().map(|l| l.document);
            let matches = self
                .in_eval
                .as_ref()
                .is_some_and(|(doc, id)| Some(*doc) == expected_doc && id == &eval_id);
            if !matches {
                return None;
            }
            self.in_eval = None;
            let reply = if ok {
                let val = value.unwrap_or(Value::Null);
                let size = serde_json::to_string(&val).unwrap_or_default().len();
                if size > MAX_ARTIFACT_EVAL_RESULT_BYTES {
                    ClientEvalReply::Error {
                        message: format!(
                            "Eval result exceeds maximum size of {MAX_ARTIFACT_EVAL_RESULT_BYTES} bytes"
                        ),
                    }
                } else {
                    ClientEvalReply::Ok {
                        value: val,
                        screenshot_png_base64: None,
                    }
                }
            } else {
                ClientEvalReply::Error {
                    message: error
                        .unwrap_or_else(|| "Eval error".to_owned())
                        .chars()
                        .take(4096)
                        .collect(),
                }
            };
            return Some(ArtifactAction::EvalFinished { eval_id, reply });
        }

        if self.in_eval.is_some() {
            match request {
                ArtifactRequest::Send { id, .. }
                | ArtifactRequest::Copy { id, .. }
                | ArtifactRequest::Download { id, .. } => {
                    self.post_now(&ArtifactEvent::Rejected {
                        id,
                        reason: BLOCKED_DURING_EVAL.to_owned(),
                    });
                    return None;
                }
                ArtifactRequest::Diagnostic { .. } => return None,
                _ => {}
            }
        }

        if self.paused {
            return match request {
                ArtifactRequest::StateMutate { id, ops } => self.accept_state_mutate(id, ops),
                other => {
                    if let Some(id) = other.id() {
                        self.post_now(&ArtifactEvent::Rejected {
                            id,
                            reason: NOT_SHOWN.to_owned(),
                        });
                    }
                    None
                }
            };
        }

        if self.is_covered {
            match request {
                ArtifactRequest::StateMutate { id, ops } => {
                    return self.accept_state_mutate(id, ops);
                }
                ArtifactRequest::Diagnostic { .. } => {}
                other => {
                    if let Some(id) = other.id() {
                        self.post_now(&ArtifactEvent::Rejected {
                            id,
                            reason: COVERED.to_owned(),
                        });
                    }
                    return None;
                }
            }
        }

        match request {
            ArtifactRequest::StateMutate { id, ops } => self.accept_state_mutate(id, ops),
            ArtifactRequest::Send { id, text } => {
                if !has_activation {
                    self.post_now(&ArtifactEvent::Rejected {
                        id,
                        reason: NO_USER_ACTIVATION.to_owned(),
                    });
                    return None;
                }
                let loaded = self.loaded.as_mut()?;
                if loaded
                    .last_send
                    .is_some_and(|last| last.elapsed().as_millis() < SEND_COOLDOWN_MS)
                {
                    self.post_now(&ArtifactEvent::Rejected {
                        id,
                        reason: "Wait a moment before sending again".to_owned(),
                    });
                    return None;
                }
                if loaded.pending_requests.len() >= MAX_ARTIFACT_PENDING_REQUESTS {
                    self.post_now(&ArtifactEvent::Rejected {
                        id,
                        reason: TOO_MANY_PENDING.to_owned(),
                    });
                    return None;
                }
                loaded.last_send = Some(Instant::now());
                loaded.pending_requests.insert(id);
                let cleaned = sanitize_prompt(&text);
                Some(ArtifactAction::PrefillComposer {
                    request: ArtifactRequestRef {
                        document: loaded.document,
                        id,
                    },
                    artifact: loaded.key.artifact,
                    name: loaded.summary.name.clone(),
                    text: cleaned,
                })
            }
            ArtifactRequest::Copy { id, text } => {
                if !has_activation {
                    self.post_now(&ArtifactEvent::Rejected {
                        id,
                        reason: NO_USER_ACTIVATION.to_owned(),
                    });
                    return None;
                }
                let loaded = self.loaded.as_mut()?;
                if loaded.pending_requests.len() >= MAX_ARTIFACT_PENDING_REQUESTS {
                    self.post_now(&ArtifactEvent::Rejected {
                        id,
                        reason: TOO_MANY_PENDING.to_owned(),
                    });
                    return None;
                }
                loaded.pending_requests.insert(id);
                Some(ArtifactAction::Copy {
                    request: ArtifactRequestRef {
                        document: loaded.document,
                        id,
                    },
                    text,
                })
            }
            ArtifactRequest::Download {
                id,
                name,
                mime,
                data_base64,
            } => {
                if !has_activation {
                    self.post_now(&ArtifactEvent::Rejected {
                        id,
                        reason: NO_USER_ACTIVATION.to_owned(),
                    });
                    return None;
                }
                let bytes = match STANDARD.decode(data_base64.as_bytes()) {
                    Ok(bytes) if bytes.len() <= MAX_ARTIFACT_DOWNLOAD_BYTES => bytes,
                    Ok(_) => {
                        self.post_now(&ArtifactEvent::Rejected {
                            id,
                            reason: "Download is too large".to_owned(),
                        });
                        return None;
                    }
                    Err(_) => {
                        self.post_now(&ArtifactEvent::Rejected {
                            id,
                            reason: "Invalid download data".to_owned(),
                        });
                        return None;
                    }
                };
                let loaded = self.loaded.as_mut()?;
                if loaded.pending_requests.len() >= MAX_ARTIFACT_PENDING_REQUESTS {
                    self.post_now(&ArtifactEvent::Rejected {
                        id,
                        reason: TOO_MANY_PENDING.to_owned(),
                    });
                    return None;
                }
                loaded.pending_requests.insert(id);
                Some(ArtifactAction::Download {
                    request: ArtifactRequestRef {
                        document: loaded.document,
                        id,
                    },
                    name: safe(&name),
                    mime,
                    bytes,
                })
            }
            req @ ArtifactRequest::Diagnostic { .. } => {
                let (message, source, line) = req.sanitized_diagnostic()?;
                let loaded = self.loaded.as_mut()?;
                if loaded.reported_diagnostics.len() >= DIAG_DEDUP_LIMIT
                    || !loaded.reported_diagnostics.insert(message.clone())
                {
                    return None;
                }
                Some(ArtifactAction::ReportDiagnostic {
                    artifact: loaded.key.artifact,
                    version: loaded.key.version,
                    message,
                    source,
                    line,
                })
            }
            ArtifactRequest::KeyDown {
                key,
                ctrl,
                meta,
                alt,
                shift,
            } => {
                if !has_activation && key != "Escape" {
                    return None;
                }
                Some(ArtifactAction::KeyDown {
                    key,
                    ctrl,
                    meta,
                    alt,
                    shift,
                })
            }
            ArtifactRequest::KeyUp { key } => Some(ArtifactAction::KeyUp(key)),
            ArtifactRequest::PointerDown => has_activation.then_some(ArtifactAction::PointerDown),
            ArtifactRequest::EvalResult { .. } => None,
        }
    }

    fn accept_state_mutate(&mut self, id: u64, ops: Vec<StateOp>) -> Option<ArtifactAction> {
        let loaded = self.loaded.as_mut()?;
        if loaded.pending_requests.len() >= MAX_ARTIFACT_PENDING_REQUESTS {
            self.post_now(&ArtifactEvent::Rejected {
                id,
                reason: TOO_MANY_PENDING.to_owned(),
            });
            return None;
        }
        loaded.pending_requests.insert(id);
        Some(ArtifactAction::StateMutate {
            request: ArtifactRequestRef {
                document: loaded.document,
                id,
            },
            artifact: loaded.key.artifact,
            ops,
        })
    }

    fn load(&mut self) {
        if self.paused {
            if self.loaded.is_some() {
                self.reload_pending = true;
            }
            return;
        }
        let (Some(loaded), Some(look), true) = (&mut self.loaded, &self.look, self.is_ready) else {
            return;
        };
        self.reload_pending = false;
        self.in_eval = None;
        loaded.document = NEXT_ARTIFACT_DOCUMENT.fetch_add(1, Ordering::Relaxed);
        loaded.loads += 1;
        loaded.has_loaded = false;
        loaded.pending_requests.clear();
        let options = ArtifactDocumentOptions {
            theme: look.page_theme(),
            platform: self.platform,
            style: look.page_style(),
            initial_state: loaded.state.clone(),
            state_rev: loaded.state_rev,
            state_schema_version: loaded.state_schema_version,
            pending: loaded.pending_count,
            has_conflict: loaded.has_conflict,
        };
        let Some((index_html, assets)) = prepare_bundle_assets(&loaded.files, &options) else {
            self.close("Missing index.html in artifact bundle");
            return;
        };
        let mut store = self.server.0.lock().unwrap_or_else(PoisonError::into_inner);
        store.clear();
        let rel = store.register(loaded.document, &self.origin, index_html, assets);
        drop(store);
        let url = format!("{}/{rel}", self.origin.trim_end_matches('/'));
        let title = loaded.summary.name.clone();
        let document = loaded.document;
        self.send(&FrameCommand::Load {
            document,
            url,
            title: &title,
        });
    }

    fn close(&mut self, why: &'static str) {
        let key = self.loaded.as_ref().map(|l| l.key.clone());
        self.unload();
        self.closed = key.map(|k| (k, why));
    }

    fn send(&self, command: &FrameCommand) {
        if self.is_ready {
            let message = json!(command);
            self.view.run(&format!("meh.receive({message})"));
        }
    }

    fn send_theme(&self) {
        if let Some(look) = &self.look {
            self.send(&FrameCommand::SetTheme {
                theme: look.page_theme(),
                background: look.colours.ink.to_string(),
            });
        }
    }

    fn post_now(&self, event: &ArtifactEvent) {
        if let Some(loaded) = self.loaded.as_ref().filter(|l| l.has_loaded) {
            self.send(&FrameCommand::Post {
                document: loaded.document,
                message: json!(event).to_string(),
            });
        }
    }

    fn post_current_state(&self) {
        if let Some(loaded) = self.loaded.as_ref().filter(|l| l.has_loaded) {
            self.post_now(&ArtifactEvent::State {
                state: loaded.state.clone(),
                rev: loaded.state_rev,
                schema_version: loaded.state_schema_version,
                pending: loaded.pending_count,
                has_conflict: loaded.has_conflict,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemePalette;
    use meh_proto::{
        id::ThreadId,
        living_artifact::{INDEX_HTML, LivingArtifactKind, LivingArtifactScope},
    };
    use std::cell::RefCell;

    #[derive(Default)]
    struct MockView {
        ran: RefCell<Vec<String>>,
        reloads: RefCell<usize>,
    }

    impl View for MockView {
        fn run(&self, js: &str) {
            self.ran.borrow_mut().push(js.to_owned());
        }
        fn reload(&self) {
            *self.reloads.borrow_mut() += 1;
        }
    }

    fn input(version: u64, state: Value) -> ArtifactViewInput {
        ArtifactViewInput {
            gateway: DeviceId::made_at(1),
            summary: LivingArtifactSummary {
                id: LivingArtifactId::made_at(2),
                kind: LivingArtifactKind::Widget,
                scope: LivingArtifactScope::Thread(ThreadId::made_at(3)),
                name: "City Map".into(),
                icon: Some("map".into()),
                latest_version: version,
                state_schema_version: 1,
                state_rev: 1,
                has_errors: false,
                created_at_ms: 1,
                updated_at_ms: 1,
                archived_at_ms: None,
            },
            files: BTreeMap::from([(INDEX_HTML.to_owned(), b"<h1>Map</h1>".to_vec())]),
            state,
            state_rev: 1,
            state_schema_version: 1,
            pending: 0,
            has_conflict: false,
        }
    }

    #[test]
    fn paused_host_accepts_state_mutate_but_refuses_send_and_rate_limits_send() {
        let mut host = ArtifactHost::new(
            MockView::default(),
            "meh-app://frame/".into(),
            Platform::Desktop,
        );
        host.set_look(&ThemePalette::of(crate::theme::Theme::MehDark, true));
        host.show(input(1, json!({"zoom": 1})));
        host.handle_message(&json!({"type": "ready"}));
        let token = host.token.clone();
        let doc = host.loaded.as_ref().unwrap().document;
        assert_eq!(
            host.handle_message(&json!({"token": token, "type": "loaded", "document": doc})),
            Some(ArtifactAction::Loaded)
        );

        host.pause();
        let mutate_msg = json!({
            "type": "state_mutate",
            "id": 1,
            "ops": [{"op": "set", "path": ["zoom"], "value": 2}]
        })
        .to_string();
        assert!(matches!(
            host.handle_message(&json!({
                "token": token,
                "type": "message",
                "document": doc,
                "message": mutate_msg,
                "user_activation": false
            })),
            Some(ArtifactAction::StateMutate { .. })
        ));

        let send_msg = json!({"type": "send", "id": 2, "text": "Check gems"}).to_string();
        assert!(
            host.handle_message(&json!({
                "token": token,
                "type": "message",
                "document": doc,
                "message": send_msg,
                "user_activation": true
            }))
            .is_none()
        );

        host.resume();
        let prefill = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": send_msg,
            "user_activation": true
        }));
        assert!(matches!(
            prefill,
            Some(ArtifactAction::PrefillComposer { text, .. }) if text == "Check gems"
        ));

        let rapid_second = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "send", "id": 3, "text": "Second"}).to_string(),
            "user_activation": true
        }));
        assert!(rapid_second.is_none());
    }

    #[test]
    fn active_eval_gates_privileged_actions_suppresses_diagnostics_and_resolves_matching_id() {
        let mut host = ArtifactHost::new(
            MockView::default(),
            "meh-app://frame/".into(),
            Platform::Desktop,
        );
        host.set_look(&ThemePalette::of(crate::theme::Theme::MehDark, true));
        host.show(input(1, json!({"count": 1})));
        host.handle_message(&json!({"type": "ready"}));
        let token = host.token.clone();
        let doc = host.loaded.as_ref().unwrap().document;
        assert_eq!(
            host.handle_message(&json!({"token": token, "type": "loaded", "document": doc})),
            Some(ArtifactAction::Loaded)
        );

        host.start_eval("eval-7".into(), "return 1;".into())
            .unwrap();
        assert_eq!(host.active_eval_id(), Some("eval-7"));

        let blocked_send = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "send", "id": 10, "text": "Sneaky"}).to_string(),
            "user_activation": true
        }));
        assert!(blocked_send.is_none());

        let suppressed_diag = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "diagnostic", "message": "Eval syntax oops"}).to_string(),
            "user_activation": false
        }));
        assert!(suppressed_diag.is_none());

        let wrong_id = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "eval_result", "eval_id": "eval-other", "ok": true, "value": 99}).to_string(),
            "user_activation": false
        }));
        assert!(wrong_id.is_none());
        assert_eq!(host.active_eval_id(), Some("eval-7"));

        let matched = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "eval_result", "eval_id": "eval-7", "ok": true, "value": {"rows": 3}}).to_string(),
            "user_activation": false
        }));
        assert_eq!(
            matched,
            Some(ArtifactAction::EvalFinished {
                eval_id: "eval-7".into(),
                reply: ClientEvalReply::Ok {
                    value: json!({"rows": 3}),
                    screenshot_png_base64: None,
                }
            })
        );
        assert_eq!(host.active_eval_id(), None);
    }
}
