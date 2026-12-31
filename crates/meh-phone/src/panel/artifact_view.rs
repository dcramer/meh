use crate::phone::ToApp;
use meh_client::{
    artifact_host::{
        ArtifactAction, ArtifactBundleServer, ArtifactHost, ArtifactRequestRef, ArtifactViewInput,
    },
    client_state::ClientState,
    link::{ArtifactInspectState, new_artifact_frame_id},
    query::LiveQuery,
    theme::ThemePalette,
    views::{needs_a_newer_gateway, places},
};
use meh_link::api::views::{GetArtifactGlances, Inside};
use meh_proto::{
    artifact::{ArtifactScope, ArtifactSummary, ArtifactVersion},
    id::{ArtifactId, DeviceId, ThreadId},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    ops::{Deref, DerefMut},
};
use tokio::{sync::watch, task::AbortHandle};

pub struct ActiveArtifactEval {
    pub eval_id: String,
    pub agent_name: Option<String>,
    pub wants_screenshot: bool,
    pub ran_script: bool,
    pub pending_value: Option<Value>,
}

pub struct MobileArtifactPreview {
    pub version: ArtifactVersion,
    pub files: BTreeMap<String, Vec<u8>>,
    pub state: Value,
}

pub enum PendingArtifactConfirmation {
    OpenLink {
        req: ArtifactRequestRef,
        url: String,
    },
    ReplaceNewDraft {
        req: Option<ArtifactRequestRef>,
        target: Option<meh_proto::thread::ThreadTarget>,
        effect: meh_client::artifact_compose::NewThreadEffect,
    },
}

impl PendingArtifactConfirmation {
    fn request(&self) -> Option<ArtifactRequestRef> {
        match self {
            Self::OpenLink { req, .. } => Some(*req),
            Self::ReplaceNewDraft { req, .. } => *req,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ArtifactSummarySig {
    name: String,
    icon: Option<String>,
    scope: ArtifactScope,
    archived_at_ms: Option<u64>,
    pinned: bool,
}

pub struct ArtifactView {
    host: ArtifactHost<ToApp>,
    active: Option<(Option<ThreadId>, ArtifactId)>,
    visible: bool,
    loading: bool,
    deleted: bool,
    error: Option<String>,
    draining: bool,
    loaded_version: Option<u64>,
    generation: u64,
    follow_generation: u64,
    frame_id: String,
    eval_allowed: bool,
    inspect_seq: u64,
    inspect_state: watch::Sender<ArtifactInspectState>,
    active_eval: Option<ActiveArtifactEval>,
    versions: Vec<ArtifactVersion>,
    versions_loading: bool,
    versions_error: Option<String>,
    preview: Option<MobileArtifactPreview>,
    preview_loading: Option<u64>,
    confirm_seq: u64,
    pending_confirmation: Option<(u64, PendingArtifactConfirmation)>,
    glances: Option<LiveQuery<GetArtifactGlances>>,
    last_ext_sig: Option<Value>,
    last_summary_sig: Option<ArtifactSummarySig>,
    fetch_abort: Option<AbortHandle>,
    follow_abort: Option<AbortHandle>,
    inspect_abort: Option<AbortHandle>,
    eval_timeout_abort: Option<AbortHandle>,
    drain_abort: Option<AbortHandle>,
    versions_abort: Option<AbortHandle>,
    preview_abort: Option<AbortHandle>,
}

impl Deref for ArtifactView {
    type Target = ArtifactHost<ToApp>;

    fn deref(&self) -> &Self::Target {
        &self.host
    }
}

impl DerefMut for ArtifactView {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.host
    }
}

impl ArtifactView {
    pub fn new(to: ToApp) -> Self {
        let base_url = if cfg!(target_os = "android") {
            "https://meh-artifact.invalid/".to_owned()
        } else {
            "meh-app://frame/".to_owned()
        };
        let (inspect_state, _) = watch::channel(ArtifactInspectState {
            version: 0,
            visible: false,
            eval_allowed: true,
            seq: 0,
        });
        Self {
            host: ArtifactHost::new(to, base_url, meh_proto::ui::html_page::Platform::Mobile),
            active: None,
            visible: false,
            loading: false,
            deleted: false,
            error: None,
            draining: false,
            loaded_version: None,
            generation: 0,
            follow_generation: 0,
            frame_id: new_artifact_frame_id("mob"),
            eval_allowed: true,
            inspect_seq: 0,
            inspect_state,
            active_eval: None,
            versions: Vec::new(),
            versions_loading: false,
            versions_error: None,
            preview: None,
            preview_loading: None,
            confirm_seq: 0,
            pending_confirmation: None,
            glances: None,
            last_ext_sig: None,
            last_summary_sig: None,
            fetch_abort: None,
            follow_abort: None,
            inspect_abort: None,
            eval_timeout_abort: None,
            drain_abort: None,
            versions_abort: None,
            preview_abort: None,
        }
    }

    pub fn bundle_server(&self) -> ArtifactBundleServer {
        self.host.server()
    }

    pub fn active(&self) -> Option<(Option<ThreadId>, ArtifactId)> {
        self.active
    }

    pub fn is_open_and_visible(&self) -> bool {
        self.active.is_some() && self.visible
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn follow_generation(&self) -> u64 {
        self.follow_generation
    }

    pub fn set_follow_generation(&mut self, gen_id: u64) {
        self.follow_generation = gen_id;
    }

    pub fn set_fetch_abort(&mut self, handle: Option<AbortHandle>) {
        if let Some(old) = self.fetch_abort.replace_opt(handle) {
            old.abort();
        }
    }

    pub fn set_follow_abort(&mut self, handle: Option<AbortHandle>) {
        if let Some(old) = self.follow_abort.replace_opt(handle) {
            old.abort();
        }
    }

    pub fn set_drain_abort(&mut self, handle: Option<AbortHandle>) {
        if let Some(old) = self.drain_abort.replace_opt(handle) {
            old.abort();
        }
    }

    pub fn set_inspect_abort(&mut self, handle: Option<AbortHandle>) {
        if let Some(old) = self.inspect_abort.replace_opt(handle) {
            old.abort();
        }
    }

    pub fn set_eval_timeout_abort(&mut self, handle: Option<AbortHandle>) {
        if let Some(old) = self.eval_timeout_abort.replace_opt(handle) {
            old.abort();
        }
    }

    pub fn set_versions_abort(&mut self, handle: Option<AbortHandle>) {
        if let Some(old) = self.versions_abort.replace_opt(handle) {
            old.abort();
        }
    }

    pub fn set_preview_abort(&mut self, handle: Option<AbortHandle>) {
        if let Some(old) = self.preview_abort.replace_opt(handle) {
            old.abort();
        }
    }

    pub fn is_previewing(&self) -> bool {
        self.preview.is_some()
    }

    pub fn preview(&self) -> Option<&MobileArtifactPreview> {
        self.preview.as_ref()
    }

    pub fn set_preview(&mut self, preview: Option<MobileArtifactPreview>) {
        self.preview = preview;
        self.preview_loading = None;
    }

    pub fn set_preview_loading(&mut self, version: Option<u64>) {
        self.preview_loading = version;
    }

    pub fn preview_loading(&self) -> Option<u64> {
        self.preview_loading
    }

    pub fn set_versions_loading(&mut self, loading: bool) {
        self.versions_loading = loading;
        if loading {
            self.versions_error = None;
        }
    }

    pub fn set_versions(&mut self, versions: Vec<ArtifactVersion>) {
        self.versions = versions;
        self.versions_loading = false;
        self.versions_error = None;
    }

    pub fn set_versions_error(&mut self, err: String) {
        self.versions_loading = false;
        self.versions_error = Some(err);
    }

    pub fn mount_preview(
        &mut self,
        gateway: DeviceId,
        summary: ArtifactSummary,
        look: &ThemePalette,
    ) {
        let Some(preview) = &self.preview else {
            return;
        };
        let mut preview_summary = summary;
        preview_summary.latest_version = preview.version.version;
        preview_summary.state_schema_version = preview.version.state_schema_version;
        self.host.set_look(look);
        self.host.show(ArtifactViewInput {
            gateway,
            summary: preview_summary,
            files: preview.files.clone(),
            state: preview.state.clone(),
            state_rev: 0,
            state_schema_version: preview.version.state_schema_version,
            pending: 0,
            has_conflict: false,
        });
    }

    pub fn frame_id(&self) -> &str {
        &self.frame_id
    }

    pub fn loaded_version(&self) -> Option<u64> {
        self.loaded_version
    }

    pub fn eval_allowed(&self) -> bool {
        self.eval_allowed
    }

    pub fn set_eval_allowed(&mut self, allowed: bool) {
        self.eval_allowed = allowed;
    }

    pub fn active_eval(&self) -> Option<&ActiveArtifactEval> {
        self.active_eval.as_ref()
    }

    pub fn active_eval_mut(&mut self) -> Option<&mut ActiveArtifactEval> {
        self.active_eval.as_mut()
    }

    pub fn set_active_eval(&mut self, eval: Option<ActiveArtifactEval>) {
        self.active_eval = eval;
    }

    pub fn take_active_eval(&mut self) -> Option<ActiveArtifactEval> {
        self.active_eval.take()
    }

    pub fn current_inspect_state(&self) -> ArtifactInspectState {
        ArtifactInspectState {
            version: self
                .host
                .displayed_version()
                .or(self.loaded_version)
                .unwrap_or(0),
            visible: self.active.is_some()
                && self.visible
                && !self.deleted
                && self.preview.is_none()
                && self.host.is_visible(),
            eval_allowed: self.eval_allowed && self.preview.is_none(),
            seq: self.inspect_seq,
        }
    }

    pub fn active_eval_id(&self) -> Option<&str> {
        self.host.active_eval_id()
    }

    pub fn is_request_current(&self, req: ArtifactRequestRef) -> bool {
        self.host.is_request_current(req)
    }

    pub fn clear_stale_pending_confirmation(&mut self) -> bool {
        if let Some((_, pending)) = &self.pending_confirmation
            && let Some(req) = pending.request()
            && !self.host.is_request_current(req)
        {
            self.pending_confirmation = None;
            return true;
        }
        false
    }

    pub fn sync_inspect_watch(&mut self) -> ArtifactInspectState {
        let state = self.current_inspect_state();
        self.inspect_state.send_replace(state);
        state
    }

    pub fn bump_and_sync_inspect_watch(&mut self) -> ArtifactInspectState {
        self.inspect_seq = self.inspect_seq.saturating_add(1);
        self.sync_inspect_watch()
    }

    pub fn inspect_state_rx(&self) -> watch::Receiver<ArtifactInspectState> {
        self.inspect_state.subscribe()
    }

    pub fn start_eval(&mut self, eval_id: String, script: String) -> Result<(), &'static str> {
        self.host.start_eval(eval_id, script)
    }

    pub fn cancel_eval(&mut self) -> Option<String> {
        self.host.cancel_eval()
    }

    pub fn begin_capture(&mut self) {
        self.host.begin_capture();
    }

    pub fn end_capture(&mut self) {
        self.host.end_capture();
    }

    pub fn reset_for_recreate(&mut self) {
        self.host.reset_for_recreate();
    }

    pub fn open(
        &mut self,
        thread: Option<ThreadId>,
        artifact: ArtifactId,
        eval_allowed: bool,
    ) -> u64 {
        self.abort_tasks();
        self.generation = self.generation.wrapping_add(1);
        self.active = Some((thread, artifact));
        self.visible = true;
        self.loading = true;
        self.deleted = false;
        self.error = None;
        self.draining = false;
        self.loaded_version = None;
        self.eval_allowed = eval_allowed;
        self.inspect_seq = 0;
        self.active_eval = None;
        self.versions.clear();
        self.versions_loading = false;
        self.versions_error = None;
        self.preview = None;
        self.preview_loading = None;
        self.pending_confirmation = None;
        self.glances = None;
        self.last_ext_sig = None;
        self.last_summary_sig = None;
        self.frame_id = new_artifact_frame_id("mob");
        self.sync_inspect_watch();
        self.host.resume();
        self.generation
    }

    pub fn close(&mut self) {
        self.abort_tasks();
        self.generation = self.generation.wrapping_add(1);
        self.active = None;
        self.visible = false;
        self.loading = false;
        self.deleted = false;
        self.error = None;
        self.draining = false;
        self.loaded_version = None;
        self.active_eval = None;
        self.versions.clear();
        self.versions_loading = false;
        self.versions_error = None;
        self.preview = None;
        self.preview_loading = None;
        self.pending_confirmation = None;
        self.glances = None;
        self.last_ext_sig = None;
        self.last_summary_sig = None;
        self.host.end_capture();
        self.sync_inspect_watch();
        self.host.pause();
        self.host.unload();
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        if visible {
            self.host.resume();
        } else {
            self.host.pause();
        }
    }

    pub fn set_loading(&mut self, loading: bool) {
        self.loading = loading;
    }

    pub fn set_deleted(&mut self, deleted: bool) {
        self.deleted = deleted;
        if deleted {
            self.loading = false;
            self.error = None;
            self.host.unload();
        }
    }

    pub fn set_error(&mut self, error: Option<String>) {
        self.error = error;
    }

    pub fn set_loaded_version(&mut self, version: Option<u64>) {
        self.loaded_version = version;
    }

    pub fn is_draining(&self) -> bool {
        self.draining
    }

    pub fn set_draining(&mut self, draining: bool) {
        self.draining = draining;
    }

    pub fn handle_message(&mut self, message: &Value) -> Option<ArtifactAction> {
        self.host.handle_message(message)
    }

    pub fn resolve_ok(&mut self, req: ArtifactRequestRef) {
        self.host.resolve(req, None);
    }

    pub fn reject_request(&mut self, req: ArtifactRequestRef, reason: &str) {
        self.host.reject(req, reason);
    }

    fn confirm_action(
        &mut self,
        question: String,
        button: &'static str,
        pending: PendingArtifactConfirmation,
    ) -> Option<Value> {
        if let Some((_, existing)) = &self.pending_confirmation {
            let still_current = existing
                .request()
                .is_none_or(|req| self.host.is_request_current(req));
            if still_current {
                if let Some(req) = pending.request() {
                    self.host
                        .reject(req, "Another confirmation is already open");
                }
                return None;
            }
            self.pending_confirmation = None;
        }
        self.confirm_seq = self.confirm_seq.wrapping_add(1);
        let number = self.confirm_seq;
        self.pending_confirmation = Some((number, pending));
        Some(json!({
            "heard": "confirm_artifact_action",
            "number": number,
            "question": question,
            "button": button,
        }))
    }

    pub fn confirm_link(&mut self, req: ArtifactRequestRef, url: String) -> Option<Value> {
        let question = format!("Open this link?\n\n{url}");
        self.confirm_action(
            question,
            "Open link",
            PendingArtifactConfirmation::OpenLink { req, url },
        )
    }

    pub fn confirm_replace_new_draft(
        &mut self,
        req: Option<ArtifactRequestRef>,
        target: Option<meh_proto::thread::ThreadTarget>,
        effect: meh_client::artifact_compose::NewThreadEffect,
    ) -> Option<Value> {
        self.confirm_action(
            meh_client::artifact_compose::REPLACE_NEW_DRAFT_QUESTION.to_owned(),
            "Replace",
            PendingArtifactConfirmation::ReplaceNewDraft {
                req,
                target,
                effect,
            },
        )
    }

    pub fn answer_confirmation(
        &mut self,
        number: u64,
        yes: bool,
    ) -> Option<(PendingArtifactConfirmation, bool)> {
        let (pending_num, pending) = self.pending_confirmation.take()?;
        if pending_num != number {
            self.pending_confirmation = Some((pending_num, pending));
            return None;
        }
        Some((pending, yes))
    }

    pub fn has_pending_confirmation(&self) -> bool {
        self.pending_confirmation.is_some()
    }

    pub fn resolve_state(
        &mut self,
        req: ArtifactRequestRef,
        state: Value,
        rev: u64,
        schema_version: u32,
        pending: usize,
        has_conflict: bool,
    ) {
        self.host.resolve(
            req,
            Some(json!({
                "state": state,
                "rev": rev,
                "schemaVersion": schema_version,
                "pending": pending,
                "hasConflict": has_conflict,
            })),
        );
    }

    pub fn sync_host(&mut self, gateway: DeviceId, board: &mut ClientState, look: &ThemePalette) {
        if self.preview.is_some() {
            return;
        }
        let Some((_, artifact)) = self.active else {
            return;
        };
        let store = board.artifacts_mut();
        let Some(files) = store.bundle_files(gateway, artifact) else {
            return;
        };
        let Some(entry) = store.entry(gateway, artifact) else {
            return;
        };
        let Some(summary) = entry.summary.clone() else {
            return;
        };
        self.host.set_look(look);
        self.host.show(ArtifactViewInput {
            gateway,
            summary,
            files,
            state: entry.optimistic_state(),
            state_rev: entry.confirmed_rev,
            state_schema_version: entry.confirmed_schema_version,
            pending: entry.pending.len(),
            has_conflict: entry.conflict().is_some(),
        });
    }

    pub fn push_state(&mut self, gateway: DeviceId, board: &ClientState) {
        if self.preview.is_some() {
            return;
        }
        let Some((_, artifact)) = self.active else {
            return;
        };
        let Some(entry) = board.artifacts().entry(gateway, artifact) else {
            return;
        };
        self.host.update_state(
            entry.optimistic_state(),
            entry.confirmed_rev,
            entry.confirmed_schema_version,
            entry.pending.len(),
            entry.conflict().is_some(),
        );
    }

    pub fn snapshot_json(&self, board: &ClientState) -> Value {
        let Some((thread, artifact)) = self.active else {
            return json!({"heard": "artifact", "open": false});
        };
        let gateway = board.link.as_ref().map(|l| l.paired().gateway);
        let entry = gateway.and_then(|gw| board.artifacts().entry(gw, artifact));
        let summary: Option<&ArtifactSummary> = entry
            .and_then(|e| e.summary.as_ref())
            .or_else(|| board.index.artifacts.get(&artifact));
        let conflict = entry.and_then(|e| e.conflict()).map(|c| {
            json!({
                "reason": c.reason,
                "schema_mismatch": c.schema_mismatch,
                "pending_count": c.pending_count,
            })
        });
        let scope_label: Option<String> = if thread.is_some() {
            summary.and_then(|s| match s.scope {
                ArtifactScope::Project(p) => Some(meh_client::project_name(&board.index, p)),
                ArtifactScope::Global => Some("Pages".to_owned()),
                ArtifactScope::Thread(_) | ArtifactScope::Space(_) => None,
            })
        } else {
            summary.and_then(|s| match s.scope {
                ArtifactScope::Space(id) => board
                    .index
                    .spaces
                    .get(&id)
                    .map(|sp| sp.name.clone())
                    .filter(|n| !n.is_empty()),
                ArtifactScope::Thread(t) => board
                    .index
                    .threads
                    .get(&t)
                    .map(|l| l.summary.title.clone())
                    .filter(|n| !n.is_empty()),
                ArtifactScope::Project(p) => Some(meh_client::project_name(&board.index, p)),
                ArtifactScope::Global => None,
            })
        };
        let parent_thread: Option<(ThreadId, String)> = if thread.is_none() {
            summary.and_then(|s| match s.scope {
                ArtifactScope::Space(id) => board
                    .index
                    .spaces
                    .get(&id)
                    .filter(|sp| !sp.deleting && board.index.threads.contains_key(&sp.thread_id))
                    .map(|sp| {
                        let name = if sp.name.is_empty() {
                            "Space"
                        } else {
                            sp.name.as_str()
                        };
                        (sp.thread_id, format!("Open {name}"))
                    }),
                ArtifactScope::Thread(t) => board.index.threads.get(&t).map(|l| {
                    let name = if l.summary.title.is_empty() {
                        "thread"
                    } else {
                        l.summary.title.as_str()
                    };
                    (t, format!("Open {name}"))
                }),
                ArtifactScope::Project(_) | ArtifactScope::Global => None,
            })
        } else {
            None
        };
        let move_targets: Vec<Value> = summary
            .map(|s| {
                meh_client::artifact_store::move_targets(&board.index, s)
                    .into_iter()
                    .map(|dest| {
                        json!({
                            "name": dest.name,
                            "label": dest.move_label(),
                            "icon": dest.icon,
                            "scope_kind": dest.target.kind_str(),
                            "scope_id": dest.target.id_str(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let project_id = summary.and_then(|s| match s.scope {
            ArtifactScope::Project(p) => Some(p),
            ArtifactScope::Thread(t) => board.index.threads.get(&t)?.target.project(),
            ArtifactScope::Space(_) | ArtifactScope::Global => None,
        });
        let pinned = board.index.state.artifacts_pinned.get(&artifact) == Some(&true);
        let is_thread_scoped = summary.is_some_and(|s| matches!(s.scope, ArtifactScope::Thread(_)));
        let pin_promote_options: Vec<Value> = summary
            .map(|s| {
                meh_client::artifact_store::pin_promote_options(&board.index, s)
                    .into_iter()
                    .map(|opt| {
                        json!({
                            "label": opt.label,
                            "scope_kind": opt.target.kind_str(),
                            "scope_id": opt.target.id_str(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let latest_ver = summary
            .map(|s| s.latest_version)
            .or(self.loaded_version)
            .unwrap_or(0);
        let latest_diags: Vec<_> = entry
            .map(|e| {
                e.diagnostics
                    .iter()
                    .filter(|d| d.version == latest_ver)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let fix_prompt = (!latest_diags.is_empty()).then(|| {
            meh_client::artifact_store::format_diagnostics_prompt(
                summary.map(|s| s.name.as_str()).unwrap_or("Artifact"),
                latest_ver,
                &latest_diags,
            )
        });
        let diagnostics_json: Vec<Value> = latest_diags
            .iter()
            .take(10)
            .map(|d| {
                json!({
                    "message": d.message,
                    "source": d.source,
                    "line": d.line,
                })
            })
            .collect();
        let now = meh_client::now_ms();
        let versions_json: Vec<Value> = self
            .versions
            .iter()
            .map(|v| {
                json!({
                    "version": v.version,
                    "note": v.note,
                    "state_schema_version": v.state_schema_version,
                    "has_checkpoint": v.state_checkpoint_hash.is_some(),
                    "when": meh_client::formatting::ago(v.created_at_ms, now),
                })
            })
            .collect();
        let preview_json = self.preview.as_ref().map(|p| {
            json!({
                "version": p.version.version,
                "state_schema_version": p.version.state_schema_version,
                "has_checkpoint": p.version.state_checkpoint_hash.is_some(),
            })
        });
        let state_schema_version = entry
            .map(|e| e.confirmed_schema_version)
            .or_else(|| summary.map(|s| s.state_schema_version))
            .unwrap_or(1);
        let state_rev = entry
            .map(|e| e.confirmed_rev)
            .or_else(|| summary.map(|s| s.state_rev))
            .unwrap_or(0);
        let extensions_json = self.extensions_json(board);
        json!({
            "heard": "artifact",
            "open": true,
            "thread": thread,
            "artifact": artifact,
            "project": project_id,
            "name": summary.map(|s| s.name.as_str()).unwrap_or("Artifact"),
            "icon": summary.and_then(|s| s.icon.as_deref()).unwrap_or("layout-grid"),
            "version": latest_ver,
            "state_schema_version": state_schema_version,
            "state_rev": state_rev,
            "scope_label": scope_label.as_deref().unwrap_or(""),
            "parent_thread": parent_thread.map(|(id, label)| json!({
                "thread": id,
                "label": label,
            })),
            "is_thread_scoped": is_thread_scoped,
            "pinned": pinned,
            "archived": summary.is_some_and(|s| s.archived_at_ms.is_some()),
            "deleted": self.deleted,
            "loading": self.loading && !self.host.is_visible(),
            "updating": self.loading && self.loaded_version.is_some() && self.preview.is_none(),
            "error": self.error.as_deref().or_else(|| self.host.problem()),
            "diagnostics": diagnostics_json,
            "fix_prompt": fix_prompt,
            "inspecting": self.active_eval.is_some(),
            "inspecting_agent": self.active_eval.as_ref().and_then(|a| a.agent_name.as_deref()),
            "eval_paused": !self.eval_allowed,
            "conflict": conflict,
            "move_targets": move_targets,
            "pin_promote_options": pin_promote_options,
            "versions": versions_json,
            "versions_loading": self.versions_loading,
            "versions_error": self.versions_error,
            "preview": preview_json,
            "preview_loading": self.preview_loading,
            "extensions": extensions_json,
        })
    }

    pub fn sync_glances(&mut self, board: &ClientState) -> bool {
        let Some((_, artifact)) = self.active else {
            self.glances = None;
            self.last_ext_sig = None;
            self.last_summary_sig = None;
            return false;
        };
        let has_any = !self.deleted
            && !needs_a_newer_gateway(&board.index)
            && places(&board.index, Inside::Artifact).next().is_some();
        if !has_any {
            self.glances = None;
        } else if self
            .glances
            .as_ref()
            .is_none_or(|g| g.of().artifact != artifact)
        {
            self.glances = Some(board.shows(GetArtifactGlances { artifact }));
        }
        let mut changed = false;
        let next_sig = Value::Array(self.extensions_json(board));
        if self.last_ext_sig.as_ref() != Some(&next_sig) {
            self.last_ext_sig = Some(next_sig);
            changed = true;
        }
        let pinned = board.index.state.artifacts_pinned.get(&artifact) == Some(&true);
        let next_summary_sig =
            board
                .index
                .artifacts
                .get(&artifact)
                .map(|summary| ArtifactSummarySig {
                    name: summary.name.clone(),
                    icon: summary.icon.clone(),
                    scope: summary.scope,
                    archived_at_ms: summary.archived_at_ms,
                    pinned,
                });
        if self.last_summary_sig != next_summary_sig {
            self.last_summary_sig = next_summary_sig;
            if let Some(summary) = board.index.artifacts.get(&artifact).cloned() {
                self.host.update_summary(summary);
            }
            changed = true;
        }
        changed
    }

    fn extensions_json(&self, board: &ClientState) -> Vec<Value> {
        if self.deleted || needs_a_newer_gateway(&board.index) {
            return Vec::new();
        }
        let glance_items = self
            .glances
            .as_ref()
            .and_then(|q| q.now().here().cloned())
            .map(|g| g.items.clone())
            .unwrap_or_default();
        places(&board.index, Inside::Artifact)
            .map(|place| {
                let glance = glance_items.iter().find(|g| g.extension == place.extension);
                let says = glance
                    .map(|g| g.says.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| place.name.clone());
                let tone = glance.and_then(|g| g.tone);
                json!({
                    "extension": place.extension,
                    "name": place.name,
                    "icon": place.icon,
                    "says": says,
                    "tone": tone,
                })
            })
            .collect()
    }

    fn abort_tasks(&mut self) {
        if let Some(h) = self.fetch_abort.take() {
            h.abort();
        }
        if let Some(h) = self.follow_abort.take() {
            h.abort();
        }
        if let Some(h) = self.inspect_abort.take() {
            h.abort();
        }
        if let Some(h) = self.eval_timeout_abort.take() {
            h.abort();
        }
        if let Some(h) = self.drain_abort.take() {
            h.abort();
        }
        if let Some(h) = self.versions_abort.take() {
            h.abort();
        }
        if let Some(h) = self.preview_abort.take() {
            h.abort();
        }
    }
}

trait ReplaceOpt<T> {
    fn replace_opt(&mut self, next: Option<T>) -> Option<T>;
}

impl<T> ReplaceOpt<T> for Option<T> {
    fn replace_opt(&mut self, next: Option<T>) -> Option<T> {
        std::mem::replace(self, next)
    }
}
