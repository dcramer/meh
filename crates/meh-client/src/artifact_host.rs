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
use meh_link::api::artifacts::ClientEvalReply;
use meh_proto::{
    artifact::{ArtifactSummary, StateOp},
    id::{ArtifactId, DeviceId, ThreadId},
    ui::{
        artifact::{
            ArtifactEvent, ArtifactQuery, ArtifactQueryTopic, ArtifactRequest, ArtifactTopicData,
            MAX_ARTIFACT_DOWNLOAD_BYTES, MAX_ARTIFACT_EVAL_RESULT_BYTES,
            MAX_ARTIFACT_PENDING_REQUESTS,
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
const KEEPS_CRASHING: &str = "This artifact keeps crashing";
const KEEPS_LEAVING: &str = "This artifact navigated to another URL, so meh closed it";
const TOO_MANY_PENDING: &str = "Too many pending requests";
const NOT_SHOWN: &str = "The artifact isn't shown";
const COVERED: &str = "Something is open over the artifact";
const BLOCKED_DURING_EVAL: &str = "Disabled while agent inspection is running";
const SEND_COOLDOWN_MS: u128 = 500;
const DIAG_DEDUP_LIMIT: usize = 16;

static NEXT_ARTIFACT_DOCUMENT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactKey {
    pub gateway: DeviceId,
    pub artifact: ArtifactId,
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
        artifact: ArtifactId,
        ops: Vec<StateOp>,
    },
    PrefillComposer {
        request: ArtifactRequestRef,
        artifact: ArtifactId,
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
    Query {
        request: ArtifactRequestRef,
        query: ArtifactQuery,
    },
    Subscribed {
        topics: BTreeSet<ArtifactQueryTopic>,
    },
    OpenThread {
        request: ArtifactRequestRef,
        thread: ThreadId,
    },
    OpenArtifact {
        request: ArtifactRequestRef,
        artifact: ArtifactId,
    },
    OpenFile {
        request: ArtifactRequestRef,
        path: String,
        line: Option<u32>,
    },
    OpenLink {
        request: ArtifactRequestRef,
        url: String,
    },
    Toast {
        request: ArtifactRequestRef,
        message: String,
    },
    ReportDiagnostic {
        artifact: ArtifactId,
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
    pub summary: ArtifactSummary,
    pub files: BTreeMap<String, Vec<u8>>,
    pub state: Value,
    pub state_rev: u64,
    pub state_schema_version: u32,
    pub pending: usize,
    pub has_conflict: bool,
}

struct LoadedArtifact {
    key: ArtifactKey,
    summary: ArtifactSummary,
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
    subscribed_topics: BTreeSet<ArtifactQueryTopic>,
    topic_snapshots: BTreeMap<ArtifactQueryTopic, ArtifactTopicData>,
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
    pending_look_dirty: bool,
    pending_view_dirty: bool,
    state_dirty: bool,
    reload_pending: bool,
    crashed_while_paused: bool,
    crashes: Crashes,
    loaded: Option<LoadedArtifact>,
    pending_swap: Option<LoadedArtifact>,
    view_state: Option<(DeviceId, ArtifactId, Value)>,
    closed: Option<(ArtifactKey, &'static str)>,
    in_eval: Option<(u64, String)>,
    in_capture: bool,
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
            pending_look_dirty: false,
            pending_view_dirty: false,
            state_dirty: false,
            reload_pending: false,
            crashed_while_paused: false,
            crashes: Crashes::default(),
            loaded: None,
            pending_swap: None,
            view_state: None,
            closed: None,
            in_eval: None,
            in_capture: false,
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

    pub fn displayed_version(&self) -> Option<u64> {
        self.loaded.as_ref().map(|loaded| loaded.key.version)
    }

    pub fn is_request_current(&self, request: ArtifactRequestRef) -> bool {
        self.loaded.as_ref().is_some_and(|loaded| {
            loaded.document == request.document && loaded.pending_requests.contains(&request.id)
        })
    }

    pub fn active_eval_id(&self) -> Option<&str> {
        self.in_eval.as_ref().map(|(_, id)| id.as_str())
    }

    pub fn start_eval(&mut self, eval_id: String, script: String) -> Result<(), &'static str> {
        if self.paused || !self.is_visible() {
            return Err("frame is not visible");
        }
        if self.pending_swap.is_some() {
            return Err("artifact is updating");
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
        self.in_capture = false;
        self.in_eval.take().map(|(_, id)| id)
    }

    pub fn begin_capture(&mut self) {
        self.in_capture = true;
    }

    pub fn end_capture(&mut self) {
        self.in_capture = false;
    }

    fn is_inspecting(&self) -> bool {
        self.in_eval.is_some() || self.in_capture
    }

    pub fn reset_for_recreate(&mut self) {
        self.is_ready = false;
        self.in_eval = None;
        self.in_capture = false;
        self.closed = None;
        self.pending_swap = None;
        self.pending_look_dirty = false;
        self.pending_view_dirty = false;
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
        if std::mem::take(&mut self.crashed_while_paused) {
            (self.look_dirty, self.state_dirty, self.reload_pending) = (false, false, false);
            self.view.reload();
            return;
        }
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
        if self.pending_swap.is_some() {
            self.pending_look_dirty = true;
        }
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
        if let Some(pending) = &mut self.pending_swap
            && pending.key == key
        {
            if input.summary.is_sandboxed && !pending.summary.is_sandboxed {
                pending.subscribed_topics.clear();
                pending.topic_snapshots.clear();
            }
            pending.summary = input.summary;
            pending.state = input.state;
            pending.state_rev = input.state_rev;
            pending.state_schema_version = input.state_schema_version;
            pending.pending_count = input.pending;
            pending.has_conflict = input.has_conflict;
            return;
        }
        if let Some(loaded) = &mut self.loaded
            && loaded.key == key
        {
            if input.summary.is_sandboxed && !loaded.summary.is_sandboxed {
                loaded.subscribed_topics.clear();
                loaded.topic_snapshots.clear();
            }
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

        let same_artifact_live = self.loaded.as_ref().is_some_and(|loaded| {
            loaded.key.gateway == key.gateway
                && loaded.key.artifact == key.artifact
                && loaded.has_loaded
        });
        let next = LoadedArtifact {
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
            subscribed_topics: BTreeSet::new(),
            topic_snapshots: BTreeMap::new(),
        };
        if same_artifact_live {
            if let Some(old_pending) = self.pending_swap.take()
                && old_pending.document != 0
            {
                let mut store = self.server.0.lock().unwrap_or_else(PoisonError::into_inner);
                store.revoke(old_pending.document);
            }
            self.pending_swap = Some(next);
            self.load_pending_swap();
            return;
        }

        let keeping_same = self
            .view_state
            .as_ref()
            .is_some_and(|(gw, art, _)| *gw == next.key.gateway && *art == next.key.artifact);
        if !keeping_same {
            self.view_state = None;
        }
        self.unload();
        self.loaded = Some(next);
        self.load();
    }

    pub fn reload(&mut self) {
        self.closed = None;
        self.crashes.clear();
        if let Some(old_pending) = self.pending_swap.take()
            && old_pending.document != 0
        {
            let mut store = self.server.0.lock().unwrap_or_else(PoisonError::into_inner);
            store.revoke(old_pending.document);
        }
        if let Some(loaded) = &mut self.loaded {
            loaded.loads = 0;
            loaded.reported_diagnostics.clear();
            loaded.subscribed_topics.clear();
            loaded.topic_snapshots.clear();
        }
        self.load();
    }

    pub fn subscribed_topics(&self) -> Vec<ArtifactQueryTopic> {
        self.loaded
            .as_ref()
            .map(|l| l.subscribed_topics.iter().copied().collect())
            .unwrap_or_default()
    }

    pub fn resolve_topic(&mut self, request: ArtifactRequestRef, data: ArtifactTopicData) {
        let value = serde_json::to_value(data).ok();
        self.resolve(request, value);
    }

    pub fn update_summary(&mut self, summary: ArtifactSummary) {
        if let Some(pending) = &mut self.pending_swap
            && pending.key.artifact == summary.id
        {
            if summary.is_sandboxed && !pending.summary.is_sandboxed {
                pending.subscribed_topics.clear();
                pending.topic_snapshots.clear();
            }
            pending.summary = summary.clone();
        }
        if let Some(loaded) = &mut self.loaded
            && loaded.key.artifact == summary.id
        {
            if summary.is_sandboxed && !loaded.summary.is_sandboxed {
                loaded.subscribed_topics.clear();
                loaded.topic_snapshots.clear();
            }
            loaded.summary = summary;
        }
    }

    pub fn push_topic(&mut self, topic: ArtifactQueryTopic, data: ArtifactTopicData) {
        let Some(loaded) = &mut self.loaded else {
            return;
        };
        if !loaded.has_loaded || self.paused || !loaded.subscribed_topics.contains(&topic) {
            return;
        }
        if loaded.topic_snapshots.get(&topic) == Some(&data) {
            return;
        }
        loaded.topic_snapshots.insert(topic, data.clone());
        self.post_now(&ArtifactEvent::TopicChanged { topic, data });
    }

    pub fn crashed(&mut self) {
        self.is_ready = false;
        self.in_eval = None;
        self.in_capture = false;
        self.pending_look_dirty = false;
        self.pending_view_dirty = false;
        if let Some(pending) = self.pending_swap.take() {
            self.loaded = Some(pending);
        }
        self.crashes.add();
        if let Some(loaded) = &mut self.loaded {
            loaded.has_loaded = false;
            loaded.loads = 0;
        }
        if self.crashes.are_too_many() {
            self.close(KEEPS_CRASHING);
        }
        if self.paused {
            self.crashed_while_paused = true;
        } else {
            self.view.reload();
        }
    }

    pub fn unload(&mut self) {
        self.closed = None;
        self.in_eval = None;
        self.in_capture = false;
        self.crashes.clear();
        self.reload_pending = false;
        self.state_dirty = false;
        self.pending_swap = None;
        self.pending_look_dirty = false;
        self.pending_view_dirty = false;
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
        if let Some(swap) = &mut self.pending_swap {
            swap.state = state.clone();
            swap.state_rev = state_rev;
            swap.state_schema_version = state_schema_version;
            swap.pending_count = pending;
            swap.has_conflict = has_conflict;
        }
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
            self.crashed_while_paused = false;
            self.send(&FrameCommand::Start {
                token: &self.token,
                max_message_bytes: None,
            });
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
                if self
                    .pending_swap
                    .as_ref()
                    .is_some_and(|pending| pending.document == document)
                {
                    let mut incoming = self.pending_swap.take()?;
                    incoming.has_loaded = true;
                    let old_doc = self.loaded.replace(incoming).map(|old| old.document);
                    if let Some(old_doc) = old_doc
                        && old_doc != 0
                    {
                        let mut store =
                            self.server.0.lock().unwrap_or_else(PoisonError::into_inner);
                        store.revoke(old_doc);
                    }
                    self.in_eval = None;
                    if std::mem::take(&mut self.pending_look_dirty)
                        && let Some(look) = self.look
                    {
                        self.post_now(&ArtifactEvent::ThemeChanged {
                            theme: look.page_theme(),
                            style: look.page_style(),
                        });
                    }
                    if std::mem::take(&mut self.pending_view_dirty) {
                        let view_val = self
                            .loaded
                            .as_ref()
                            .and_then(|l| self.current_view_state(l.key.gateway, l.key.artifact))
                            .unwrap_or(Value::Null);
                        self.post_now(&ArtifactEvent::ViewState { state: view_val });
                    }
                    self.post_current_state();
                    return Some(ArtifactAction::Loaded);
                }
                let loaded = self.loaded.as_mut().filter(|l| l.document == document)?;
                loaded.has_loaded = true;
                self.post_current_state();
                Some(ArtifactAction::Loaded)
            }
            FrameEvent::NavigatedAway { document } => {
                if self
                    .pending_swap
                    .as_ref()
                    .is_some_and(|pending| pending.document == document)
                {
                    self.pending_swap = None;
                    self.pending_look_dirty = false;
                    self.pending_view_dirty = false;
                    let mut store = self.server.0.lock().unwrap_or_else(PoisonError::into_inner);
                    store.revoke(document);
                    return None;
                }
                let matches_loaded = self.loaded.as_ref().is_some_and(|l| l.document == document);
                if !matches_loaded {
                    return None;
                }
                if let Some(pending) = self.pending_swap.take() {
                    self.pending_look_dirty = false;
                    self.pending_view_dirty = false;
                    self.loaded = Some(pending);
                    self.load();
                    return None;
                }
                let loaded = self.loaded.as_mut()?;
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

        if let ArtifactRequest::ViewState { state } = request {
            let loaded = self.loaded.as_ref()?;
            if state.is_null() {
                self.view_state = None;
            } else {
                self.view_state = Some((loaded.key.gateway, loaded.key.artifact, state));
            }
            if self.pending_swap.is_some() {
                self.pending_view_dirty = true;
            }
            return None;
        }

        if self.is_inspecting() {
            match request {
                ArtifactRequest::Send { id, .. }
                | ArtifactRequest::Copy { id, .. }
                | ArtifactRequest::Download { id, .. }
                | ArtifactRequest::OpenThread { id, .. }
                | ArtifactRequest::OpenArtifact { id, .. }
                | ArtifactRequest::OpenFile { id, .. }
                | ArtifactRequest::OpenLink { id, .. }
                | ArtifactRequest::Toast { id, .. } => {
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
                ArtifactRequest::Query { id, topic, filter } => {
                    self.accept_query(id, topic, filter)
                }
                ArtifactRequest::Subscribe { topics } => self.accept_subscribe(topics),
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
                ArtifactRequest::Query { id, topic, filter } => {
                    return self.accept_query(id, topic, filter);
                }
                ArtifactRequest::Subscribe { topics } => {
                    return self.accept_subscribe(topics);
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
            ArtifactRequest::Query { id, topic, filter } => self.accept_query(id, topic, filter),
            ArtifactRequest::Subscribe { topics } => self.accept_subscribe(topics),
            ArtifactRequest::OpenThread { id, thread } => {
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
                Some(ArtifactAction::OpenThread {
                    request: ArtifactRequestRef {
                        document: loaded.document,
                        id,
                    },
                    thread,
                })
            }
            ArtifactRequest::OpenArtifact { id, artifact } => {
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
                Some(ArtifactAction::OpenArtifact {
                    request: ArtifactRequestRef {
                        document: loaded.document,
                        id,
                    },
                    artifact,
                })
            }
            ArtifactRequest::OpenFile { id, path, line } => {
                if !has_activation {
                    self.post_now(&ArtifactEvent::Rejected {
                        id,
                        reason: NO_USER_ACTIVATION.to_owned(),
                    });
                    return None;
                }
                let cleaned = path.trim().to_owned();
                let loaded = self.loaded.as_mut()?;
                if loaded.pending_requests.len() >= MAX_ARTIFACT_PENDING_REQUESTS {
                    self.post_now(&ArtifactEvent::Rejected {
                        id,
                        reason: TOO_MANY_PENDING.to_owned(),
                    });
                    return None;
                }
                loaded.pending_requests.insert(id);
                Some(ArtifactAction::OpenFile {
                    request: ArtifactRequestRef {
                        document: loaded.document,
                        id,
                    },
                    path: cleaned,
                    line,
                })
            }
            ArtifactRequest::OpenLink { id, url } => {
                if !has_activation {
                    self.post_now(&ArtifactEvent::Rejected {
                        id,
                        reason: NO_USER_ACTIVATION.to_owned(),
                    });
                    return None;
                }
                let cleaned = url.trim().to_owned();
                let loaded = self.loaded.as_mut()?;
                if loaded.pending_requests.len() >= MAX_ARTIFACT_PENDING_REQUESTS {
                    self.post_now(&ArtifactEvent::Rejected {
                        id,
                        reason: TOO_MANY_PENDING.to_owned(),
                    });
                    return None;
                }
                loaded.pending_requests.insert(id);
                Some(ArtifactAction::OpenLink {
                    request: ArtifactRequestRef {
                        document: loaded.document,
                        id,
                    },
                    url: cleaned,
                })
            }
            ArtifactRequest::ViewState { .. } => None,
            ArtifactRequest::Toast { id, message } => {
                if !has_activation {
                    self.post_now(&ArtifactEvent::Rejected {
                        id,
                        reason: NO_USER_ACTIVATION.to_owned(),
                    });
                    return None;
                }
                let cleaned = sanitize_prompt(&message).trim().to_owned();
                let loaded = self.loaded.as_mut()?;
                if loaded.pending_requests.len() >= MAX_ARTIFACT_PENDING_REQUESTS {
                    self.post_now(&ArtifactEvent::Rejected {
                        id,
                        reason: TOO_MANY_PENDING.to_owned(),
                    });
                    return None;
                }
                loaded.pending_requests.insert(id);
                Some(ArtifactAction::Toast {
                    request: ArtifactRequestRef {
                        document: loaded.document,
                        id,
                    },
                    message: cleaned,
                })
            }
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

    fn accept_query(
        &mut self,
        id: u64,
        topic: ArtifactQueryTopic,
        filter: Value,
    ) -> Option<ArtifactAction> {
        let query = match ArtifactQuery::from_parts(topic, filter) {
            Ok(query) => query,
            Err(reason) => {
                self.post_now(&ArtifactEvent::Rejected { id, reason });
                return None;
            }
        };
        let is_sandboxed = self.loaded.as_ref().is_some_and(|l| l.summary.is_sandboxed);
        if is_sandboxed && !matches!(query, ArtifactQuery::Context) {
            self.post_now(&ArtifactEvent::Rejected {
                id,
                reason: "Workspace queries are disabled for sandboxed artifacts".to_owned(),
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
        Some(ArtifactAction::Query {
            request: ArtifactRequestRef {
                document: loaded.document,
                id,
            },
            query,
        })
    }

    fn accept_subscribe(&mut self, topics: Vec<String>) -> Option<ArtifactAction> {
        let loaded = self.loaded.as_mut()?;
        let is_sandboxed = loaded.summary.is_sandboxed;
        let valid: BTreeSet<ArtifactQueryTopic> = topics
            .into_iter()
            .filter_map(|raw| serde_json::from_value::<ArtifactQueryTopic>(Value::String(raw)).ok())
            .filter(|topic| !is_sandboxed || *topic == ArtifactQueryTopic::Context)
            .collect();
        loaded.subscribed_topics = valid.clone();
        loaded
            .topic_snapshots
            .retain(|k, _| loaded.subscribed_topics.contains(k));
        Some(ArtifactAction::Subscribed { topics: valid })
    }

    fn accept_state_mutate(&mut self, id: u64, ops: Vec<StateOp>) -> Option<ArtifactAction> {
        if self.pending_swap.is_some() {
            self.post_now(&ArtifactEvent::Rejected {
                id,
                reason: "Artifact is updating to a new version".to_owned(),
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
        Some(ArtifactAction::StateMutate {
            request: ArtifactRequestRef {
                document: loaded.document,
                id,
            },
            artifact: loaded.key.artifact,
            ops,
        })
    }

    pub fn saved_view(&self) -> Value {
        json!(self.view_state)
    }

    pub fn restore_view(&mut self, saved: Value) {
        self.view_state = serde_json::from_value(saved).ok().flatten();
    }

    fn current_view_state(&self, gateway: DeviceId, artifact: ArtifactId) -> Option<Value> {
        self.view_state
            .as_ref()
            .filter(|(gw, art, _)| *gw == gateway && *art == artifact)
            .map(|(_, _, state)| state.clone())
    }

    fn load_pending_swap(&mut self) {
        if self.paused {
            if let Some(pending) = self.pending_swap.take() {
                self.loaded = Some(pending);
                self.reload_pending = true;
            }
            return;
        }
        let Some(look) = self.look else {
            return;
        };
        if !self.is_ready {
            return;
        }
        let Some(mut pending) = self.pending_swap.take() else {
            return;
        };
        let view_state = self.current_view_state(pending.key.gateway, pending.key.artifact);
        pending.document = NEXT_ARTIFACT_DOCUMENT.fetch_add(1, Ordering::Relaxed);
        pending.loads += 1;
        pending.has_loaded = false;
        pending.pending_requests.clear();
        let options = ArtifactDocumentOptions {
            theme: look.page_theme(),
            platform: self.platform,
            style: look.page_style(),
            initial_state: pending.state.clone(),
            state_rev: pending.state_rev,
            state_schema_version: pending.state_schema_version,
            pending: pending.pending_count,
            has_conflict: pending.has_conflict,
            view_state,
            check_fixtures: None,
        };
        self.pending_look_dirty = false;
        self.pending_view_dirty = false;
        let Some((index_html, assets)) = prepare_bundle_assets(&pending.files, &options) else {
            self.close("Missing index.html in artifact bundle");
            return;
        };
        let mut store = self.server.0.lock().unwrap_or_else(PoisonError::into_inner);
        let rel = store.register(pending.document, &self.origin, index_html, assets);
        drop(store);
        let url = format!("{}/{rel}", self.origin.trim_end_matches('/'));
        let title = pending.summary.name.clone();
        let document = pending.document;
        self.pending_swap = Some(pending);
        self.send(&FrameCommand::Load {
            document,
            url,
            title: &title,
            swap: true,
            allow_forms: true,
        });
    }

    fn load(&mut self) {
        if self.paused {
            if self.loaded.is_some() {
                self.reload_pending = true;
            }
            return;
        }
        let Some(look) = self.look else {
            return;
        };
        if !self.is_ready {
            return;
        }
        let Some((gw, art)) = self
            .loaded
            .as_ref()
            .map(|l| (l.key.gateway, l.key.artifact))
        else {
            return;
        };
        let view_state = self.current_view_state(gw, art);
        let Some(loaded) = &mut self.loaded else {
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
            view_state,
            check_fixtures: None,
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
            swap: false,
            allow_forms: true,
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
        artifact::{ArtifactKind, INDEX_HTML},
        id::ThreadId,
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

    fn load_path(command: &str) -> String {
        let start = command.find("meh-app://frame/").unwrap() + "meh-app://frame".len();
        let rest = &command[start..];
        rest[..rest.find('"').unwrap()].to_owned()
    }

    fn input(version: u64, state: Value) -> ArtifactViewInput {
        ArtifactViewInput {
            gateway: DeviceId::made_at(1),
            summary: ArtifactSummary {
                id: ArtifactId::made_at(2),
                kind: ArtifactKind::Widget,
                owner: ThreadId::made_at(3),
                owner_device: None,
                ownership_generation: 0,
                name: "City Map".into(),
                icon: Some("map".into()),
                latest_version: version,
                state_schema_version: 1,
                state_rev: 1,
                has_errors: false,
                is_sandboxed: false,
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

    #[test]
    fn queries_subscriptions_and_click_gated_workspace_actions() {
        let mut host = ArtifactHost::new(
            MockView::default(),
            "meh-app://frame/".into(),
            Platform::Desktop,
        );
        host.set_look(&ThemePalette::of(crate::theme::Theme::MehDark, true));
        let first = input(1, json!({"count": 1}));
        let gateway_id = first.gateway;
        let artifact_id = first.summary.id;
        host.show(first);
        host.handle_message(&json!({"type": "ready"}));
        let token = host.token.clone();
        let doc = host.loaded.as_ref().unwrap().document;
        let v1_path = load_path(host.view().ran.borrow().last().unwrap());
        assert_eq!(
            host.handle_message(&json!({"token": token, "type": "loaded", "document": doc})),
            Some(ArtifactAction::Loaded)
        );

        let query = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "query", "id": 10, "topic": "devices"}).to_string(),
            "user_activation": false
        }));
        assert!(matches!(
            query,
            Some(ArtifactAction::Query {
                query: ArtifactQuery::Devices,
                ..
            })
        ));

        let bad_topic = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "query", "id": 11, "topic": "secrets"}).to_string(),
            "user_activation": false
        }));
        assert!(bad_topic.is_none());

        let sub = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "subscribe", "topics": ["devices", "future_unknown_topic"]}).to_string(),
            "user_activation": false
        }));
        assert!(matches!(
            sub,
            Some(ArtifactAction::Subscribed { ref topics })
                if topics.len() == 1 && topics.contains(&ArtifactQueryTopic::Devices)
        ));
        assert_eq!(host.subscribed_topics(), vec![ArtifactQueryTopic::Devices]);

        let dev = DeviceId::made_at(1);
        let sample = |is_online: bool| {
            ArtifactTopicData::Devices(vec![meh_proto::ui::artifact::ArtifactDeviceView {
                id: dev,
                name: "Truckee".into(),
                status: if is_online {
                    meh_proto::ui::artifact::ArtifactDeviceStatus::Online
                } else {
                    meh_proto::ui::artifact::ArtifactDeviceStatus::Offline
                },
                is_online,
                seen_ms: None,
                system: "linux".into(),
                machine: None,
                tags: vec![],
                problems_count: 0,
                load: None,
            }])
        };
        let before = host.view().ran.borrow().len();
        host.push_topic(ArtifactQueryTopic::Devices, sample(false));
        assert_eq!(host.view().ran.borrow().len(), before + 1);
        host.push_topic(ArtifactQueryTopic::Devices, sample(false));
        assert_eq!(host.view().ran.borrow().len(), before + 1);
        host.push_topic(ArtifactQueryTopic::Devices, sample(true));
        assert_eq!(host.view().ran.borrow().len(), before + 2);

        let unclicked_open = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "open_file", "id": 12, "path": "README.md"}).to_string(),
            "user_activation": false
        }));
        assert!(unclicked_open.is_none());

        let clicked_open = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "open_file", "id": 13, "path": "README.md", "line": 42}).to_string(),
            "user_activation": true
        }));
        assert!(matches!(
            clicked_open,
            Some(ArtifactAction::OpenFile { ref path, line: Some(42), .. }) if path == "README.md"
        ));

        let clicked_toast = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "toast", "id": 14, "message": "Saved"}).to_string(),
            "user_activation": true
        }));
        assert!(matches!(
            clicked_toast,
            Some(ArtifactAction::Toast { ref message, .. }) if message == "Saved"
        ));

        host.begin_capture();
        let blocked_during_capture = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "toast", "id": 15, "message": "Nope"}).to_string(),
            "user_activation": true
        }));
        assert!(blocked_during_capture.is_none());
        host.end_capture();

        let unclicked_link = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "open_link", "id": 18, "url": "https://example.com"}).to_string(),
            "user_activation": false
        }));
        assert!(unclicked_link.is_none());

        let clicked_link = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "open_link", "id": 19, "url": "https://example.com"}).to_string(),
            "user_activation": true
        }));
        assert!(matches!(
            clicked_link,
            Some(ArtifactAction::OpenLink { ref url, .. }) if url == "https://example.com"
        ));

        host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "view_state", "state": {"camera": [12, 34]}}).to_string(),
            "user_activation": false
        }));

        let mut failing_v2 = input(2, json!({}));
        failing_v2.gateway = gateway_id;
        failing_v2.summary.id = artifact_id;
        host.show(failing_v2);
        let failed_doc = host.pending_swap.as_ref().unwrap().document;
        assert!(host.is_visible());
        assert_eq!(host.loaded.as_ref().unwrap().document, doc);
        host.handle_message(
            &json!({"token": token, "type": "navigated_away", "document": failed_doc}),
        );
        assert!(host.pending_swap.is_none());
        assert!(host.is_visible());
        assert_eq!(host.loaded.as_ref().unwrap().document, doc);

        let mut sandboxed_input = input(3, json!({}));
        sandboxed_input.gateway = gateway_id;
        sandboxed_input.summary.id = artifact_id;
        sandboxed_input.summary.is_sandboxed = true;
        host.show(sandboxed_input);
        assert!(host.is_visible());
        assert_eq!(host.loaded.as_ref().unwrap().document, doc);
        let doc2 = host.pending_swap.as_ref().unwrap().document;
        let last_cmd = host.view().ran.borrow().last().unwrap().clone();
        assert!(last_cmd.contains("\"swap\":true"));
        assert_eq!(*host.view().reloads.borrow(), 0);
        let v2_path = load_path(&last_cmd);
        let v2_html = host
            .server()
            .serve(&v2_path, true)
            .expect("v2 index served during swap");
        let v2_text = String::from_utf8(v2_html.body).unwrap();
        assert!(v2_text.contains("\"camera\":[12,34]"));
        assert!(host.server().serve(&v1_path, true).is_some());
        host.handle_message(&json!({"token": token, "type": "loaded", "document": doc2}));
        assert!(host.pending_swap.is_none());
        assert_eq!(host.loaded.as_ref().unwrap().document, doc2);
        assert!(host.server().serve(&v1_path, true).is_none());
        let blocked_query = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc2,
            "message": json!({"type": "query", "id": 16, "topic": "devices"}).to_string(),
            "user_activation": false
        }));
        assert!(blocked_query.is_none());
        let allowed_ctx = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc2,
            "message": json!({"type": "query", "id": 17, "topic": "context"}).to_string(),
            "user_activation": false
        }));
        assert!(matches!(
            allowed_ctx,
            Some(ArtifactAction::Query {
                query: ArtifactQuery::Context,
                ..
            })
        ));

        let other = input(1, json!({}));
        host.show(other);
        assert!(host.pending_swap.is_none());
        assert!(host.view_state.is_none());
        assert_eq!(*host.view().reloads.borrow(), 1);
        host.handle_message(&json!({"type": "ready"}));
        let last_cmd = host.view().ran.borrow().last().unwrap().clone();
        assert!(last_cmd.contains("\"swap\":false"));
        let v3_path = load_path(&last_cmd);
        let other_html = host
            .server()
            .serve(&v3_path, true)
            .expect("other artifact served");
        assert!(
            !String::from_utf8(other_html.body)
                .unwrap()
                .contains("\"camera\":[12,34]")
        );
    }

    #[test]
    fn a_page_that_crashes_while_hidden_starts_again_once_shown_with_its_view() {
        let mut host = ArtifactHost::new(
            MockView::default(),
            "meh-app://frame/".into(),
            Platform::Desktop,
        );
        host.set_look(&ThemePalette::of(crate::theme::Theme::MehDark, true));
        let first = input(1, json!({}));
        let (gateway, artifact) = (first.gateway, first.summary.id);
        host.show(first);
        host.handle_message(&json!({"type": "ready"}));
        let token = host.token.clone();
        let doc = host.loaded.as_ref().unwrap().document;
        host.handle_message(&json!({"token": token, "type": "loaded", "document": doc}));
        host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc,
            "message": json!({"type": "view_state", "state": {"tab": "map"}}).to_string(),
            "user_activation": false
        }));

        host.pause();
        host.crashed();
        assert_eq!(*host.view().reloads.borrow(), 0, "nobody sees it");
        host.resume();
        assert_eq!(*host.view().reloads.borrow(), 1);
        host.handle_message(&json!({"type": "ready"}));
        let served = |host: &ArtifactHost<MockView>| {
            let ran = host.view().ran.borrow();
            let path = load_path(ran.last().unwrap());
            let page = host.server().serve(&path, true).unwrap();
            String::from_utf8(page.body).unwrap()
        };
        assert!(served(&host).contains(r#""tab":"map""#));

        let saved = host.saved_view();
        let mut again = ArtifactHost::new(
            MockView::default(),
            "meh-app://frame/".into(),
            Platform::Desktop,
        );
        again.restore_view(saved);
        again.set_look(&ThemePalette::of(crate::theme::Theme::MehDark, true));
        let mut same = input(1, json!({}));
        (same.gateway, same.summary.id) = (gateway, artifact);
        again.show(same);
        again.handle_message(&json!({"type": "ready"}));
        assert!(served(&again).contains(r#""tab":"map""#), "made again");
    }

    #[test]
    fn pending_swap_guards_mutations_reconciles_state_theme_view_and_handles_crash_and_nav() {
        let mut host = ArtifactHost::new(
            MockView::default(),
            "meh-app://frame/".into(),
            Platform::Desktop,
        );
        host.set_look(&ThemePalette::of(crate::theme::Theme::MehDark, true));
        let v1 = input(1, json!({"count": 1}));
        let gw = v1.gateway;
        let art = v1.summary.id;
        host.show(v1);
        host.handle_message(&json!({"type": "ready"}));
        let token = host.token.clone();
        let doc1 = host.loaded.as_ref().unwrap().document;
        assert_eq!(
            host.handle_message(&json!({"token": token, "type": "loaded", "document": doc1})),
            Some(ArtifactAction::Loaded)
        );
        assert_eq!(host.displayed_version(), Some(1));

        host.set_covered(true);
        host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc1,
            "message": json!({"type": "view_state", "state": {"tab": "map"}}).to_string(),
            "user_activation": false
        }));
        assert_eq!(
            host.view_state.as_ref().map(|(_, _, v)| v.clone()),
            Some(json!({"tab": "map"}))
        );
        host.set_covered(false);

        let link_action = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc1,
            "message": json!({"type": "open_link", "id": 50, "url": "https://example.com"}).to_string(),
            "user_activation": true
        }));
        let link_req = match link_action {
            Some(ArtifactAction::OpenLink { request, .. }) => request,
            other => panic!("expected OpenLink, got {other:?}"),
        };
        assert!(host.is_request_current(link_req));

        let mut v2 = input(2, json!({"count": 2}));
        v2.gateway = gw;
        v2.summary.id = art;
        host.show(v2);
        assert_eq!(host.displayed_version(), Some(1));
        assert!(
            host.start_eval("eval-swap".into(), "return 1;".into())
                .is_err()
        );

        let rejected_v1_mutate = host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc1,
            "message": json!({"type": "state_mutate", "id": 51, "ops": [{"op": "set", "path": ["count"], "value": 99}]}).to_string(),
            "user_activation": false
        }));
        assert!(rejected_v1_mutate.is_none());

        host.update_state(json!({"count": 42}), 7, 2, 0, false);
        host.set_look(&ThemePalette::of(crate::theme::Theme::MehLight, false));
        host.handle_message(&json!({
            "token": token,
            "type": "message",
            "document": doc1,
            "message": json!({"type": "view_state", "state": {"tab": "economy"}}).to_string(),
            "user_activation": false
        }));

        let doc2 = host.pending_swap.as_ref().unwrap().document;
        let before = host.view().ran.borrow().len();
        assert_eq!(
            host.handle_message(&json!({"token": token, "type": "loaded", "document": doc2})),
            Some(ArtifactAction::Loaded)
        );
        assert_eq!(host.displayed_version(), Some(2));
        assert!(!host.is_request_current(link_req));
        let promoted_cmds = host.view().ran.borrow()[before..].join("\n");
        assert!(promoted_cmds.contains("theme_changed"), "{promoted_cmds}");
        assert!(promoted_cmds.contains("view_state"), "{promoted_cmds}");
        assert!(promoted_cmds.contains("economy"), "{promoted_cmds}");
        assert!(
            promoted_cmds.contains("\\\"count\\\":42"),
            "{promoted_cmds}"
        );

        let mut v3 = input(3, json!({"count": 43}));
        v3.gateway = gw;
        v3.summary.id = art;
        host.show(v3);
        host.crashed();
        assert!(host.pending_swap.is_none());
        assert_eq!(host.displayed_version(), Some(3));
        host.handle_message(&json!({"type": "ready"}));
        let doc3 = host.loaded.as_ref().unwrap().document;
        assert_eq!(
            host.handle_message(&json!({"token": token, "type": "loaded", "document": doc3})),
            Some(ArtifactAction::Loaded)
        );

        let mut v4 = input(4, json!({"count": 44}));
        v4.gateway = gw;
        v4.summary.id = art;
        host.show(v4);
        host.handle_message(&json!({"token": token, "type": "navigated_away", "document": doc3}));
        assert!(host.pending_swap.is_none());
        assert_eq!(host.displayed_version(), Some(4));

        let mut bad_v5 = input(5, json!({}));
        bad_v5.gateway = gw;
        bad_v5.summary.id = art;
        bad_v5.files.clear();
        let doc4 = host.loaded.as_ref().unwrap().document;
        host.handle_message(&json!({"token": token, "type": "loaded", "document": doc4}));
        host.show(bad_v5);
        assert!(host.closed_reason().is_some());
    }
}
