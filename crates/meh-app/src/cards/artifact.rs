mod extension_drawer;

use self::extension_drawer::ArtifactExtensionDrawer;
use super::{CardEvent, CardMenuLine, OpenCard, OpenCardArgs, RenderCardCtx, WebSurface, watch};
use crate::{
    app_state::AppState,
    artifact_view::{ArtifactFrame, ArtifactView, ArtifactViewEvent},
    shell::Shell,
    theme::{MONO, button_ground, button_pointed_at, look},
    ui,
    ui_inspector::Named as _,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    artifact_host::{ArtifactAction, ArtifactRequestRef, ArtifactViewInput},
    artifact_queries::{context_from_index, query_topic_default, run_query},
    artifact_store::{ApplyEventResult, can_keep_globally, format_diagnostics_prompt},
    formatting,
    link::{ArtifactInspectState, new_artifact_frame_id},
    now_ms,
    query::LiveQuery,
    views::{needs_a_newer_gateway, places},
};
use meh_link::api::{
    artifacts::{
        ArtifactEvent, ArtifactInspectEvent, ClaimArtifactEval, ClientEvalReply,
        ListArtifactVersions, MAX_EVAL_TIMEOUT_MS, ManageArtifact, ManageArtifactAction,
        MutateArtifactState, ReadArtifact, ReplyArtifactEval, ReportArtifactDiagnostic,
        UpdateArtifactFrame,
    },
    views::{GetArtifactGlances, Inside},
};
use meh_proto::{
    artifact::{
        ArtifactDiagnostic, ArtifactMessageOrigin, ArtifactScope, ArtifactSummary, ArtifactVersion,
        StateMutationOutcome,
    },
    id::{ArtifactId, DeviceId, ThreadId},
    ui::Tone,
};
use std::{collections::BTreeMap, rc::Rc, time::Duration};
use tokio::sync::watch;

const MENU_SPOT: &str = "artifact-menu";

struct ActiveEval {
    eval_id: String,
    agent_name: Option<String>,
    wants_screenshot: bool,
    ran_script: bool,
}

struct ArtifactPreview {
    version: ArtifactVersion,
    files: BTreeMap<String, Vec<u8>>,
    state: serde_json::Value,
}

struct ArtifactCardView {
    thread: Option<ThreadId>,
    artifact: ArtifactId,
    hub: Entity<AppState>,
    view: Entity<ArtifactView>,
    _view_sub: [Subscription; 2],
    is_shown: bool,
    shell_covered: bool,
    in_tab: bool,
    loading: bool,
    deleted: bool,
    error: Option<String>,
    error_details_open: bool,
    draining: bool,
    loaded_version: Option<u64>,
    fetch_seq: u64,
    last_palette: Option<meh_client::theme::ThemePalette>,
    last_pushed_state_gen: Option<u64>,
    last_pushed_topics_gen: Option<u64>,
    last_pushed_sandboxed: Option<bool>,
    drain_retries: u32,
    subscription: Option<(DeviceId, u64)>,
    frame_id: String,
    eval_allowed: bool,
    inspect_seq: u64,
    inspect_state: watch::Sender<ArtifactInspectState>,
    active_eval: Option<ActiveEval>,
    history_open: bool,
    versions_loading: bool,
    versions: Vec<ArtifactVersion>,
    versions_error: Option<String>,
    preview: Option<ArtifactPreview>,
    preview_loading: Option<u64>,
    source_open: bool,
    source_file: Option<String>,
    glances: Option<LiveQuery<GetArtifactGlances>>,
    ext_drawer: Option<ArtifactExtensionDrawer>,
    history_scroll: ScrollHandle,
    source_scroll: ScrollHandle,
    _fetch_task: Option<Task<()>>,
    _follow_task: Option<Task<()>>,
    _inspect_task: Option<Task<()>>,
    _eval_timeout_task: Option<Task<()>>,
    _eval_snapshot_task: Option<Task<()>>,
    _drain_task: Option<Task<()>>,
    _drain_retry_task: Option<Task<()>>,
    _versions_task: Option<Task<()>>,
    _preview_task: Option<Task<()>>,
}

impl EventEmitter<CardEvent> for ArtifactCardView {}

impl ArtifactCardView {
    fn new(
        thread: Option<ThreadId>,
        artifact: ArtifactId,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let view = ArtifactView::new(!args.in_tab, cx);
        let view_events = cx.subscribe_in(&view, window, |this, _, event, window, cx| {
            let ArtifactViewEvent::Action { frame, action } = event;
            this.handle_action(frame.clone(), action.clone(), window, cx);
        });
        let view_changed = cx.observe(&view, |_, _, cx| cx.notify());
        cx.on_release(|this, cx| {
            this.draining = false;
            this._drain_task = None;
            if let Some((gateway, sub_id)) = this.subscription.take() {
                this.hub.update(cx, |hub, _| {
                    hub.board
                        .artifacts_mut()
                        .unsubscribe(gateway, this.artifact, sub_id);
                });
            }
        })
        .detach();
        cx.observe_in(&args.hub, window, |this, _, window, cx| {
            if !this.is_shown {
                return;
            }
            this.sync_theme(cx);
            let indexed = this
                .hub
                .read(cx)
                .index
                .artifacts
                .get(&this.artifact)
                .cloned();
            if let Some(summary) = indexed {
                let sandbox_changed = this.last_pushed_sandboxed != Some(summary.is_sandboxed);
                if this
                    .loaded_version
                    .is_some_and(|v| v != summary.latest_version)
                    && !this.loading
                {
                    this.fetch(window, cx);
                } else {
                    if sandbox_changed {
                        this.last_pushed_sandboxed = Some(summary.is_sandboxed);
                        this.view.update(cx, |view, cx| {
                            view.with_host(cx, |host| host.update_summary(summary));
                        });
                    }
                    this.push_state_to_host(cx);
                }
            } else {
                this.push_state_to_host(cx);
            }
            this.push_subscribed_topics(false, cx);
            this.sync_ext_glances(cx);
        })
        .detach();
        let eval_allowed = !args.hub.read(cx).board.artifacts().is_eval_paused(artifact);
        let (inspect_state, _) = watch::channel(ArtifactInspectState {
            version: 0,
            visible: false,
            eval_allowed,
            seq: 0,
        });
        Self {
            thread,
            artifact,
            hub: args.hub,
            view,
            _view_sub: [view_events, view_changed],
            is_shown: false,
            shell_covered: false,
            in_tab: args.in_tab,
            loading: false,
            deleted: false,
            error: None,
            error_details_open: false,
            draining: false,
            loaded_version: None,
            fetch_seq: 0,
            last_palette: None,
            last_pushed_state_gen: None,
            last_pushed_topics_gen: None,
            last_pushed_sandboxed: None,
            drain_retries: 0,
            subscription: None,
            frame_id: new_artifact_frame_id("desk"),
            eval_allowed,
            inspect_seq: 0,
            inspect_state,
            active_eval: None,
            history_open: false,
            versions_loading: false,
            versions: Vec::new(),
            versions_error: None,
            preview: None,
            preview_loading: None,
            source_open: false,
            source_file: None,
            glances: None,
            ext_drawer: None,
            history_scroll: ScrollHandle::new(),
            source_scroll: ScrollHandle::new(),
            _fetch_task: None,
            _follow_task: None,
            _inspect_task: None,
            _eval_timeout_task: None,
            _eval_snapshot_task: None,
            _drain_task: None,
            _drain_retry_task: None,
            _versions_task: None,
            _preview_task: None,
        }
    }

    fn sync_covered(&mut self, cx: &mut Context<Self>) {
        let covered = self.shell_covered
            || self.history_open
            || self.source_open
            || self.ext_drawer.is_some();
        self.view.update(cx, |v, cx| v.set_covered(covered, cx));
    }

    fn sync_ext_glances(&mut self, cx: &mut Context<Self>) {
        let (has_any, drawer_still_there) = {
            let hub = self.hub.read(cx);
            let has_any = self.is_shown
                && !self.deleted
                && !needs_a_newer_gateway(&hub.index)
                && places(&hub.index, Inside::Artifact).next().is_some();
            let drawer_still_there = self.ext_drawer.as_ref().is_none_or(|drawer| {
                places(&hub.index, Inside::Artifact).any(|p| p.extension == drawer.extension)
            });
            (has_any, drawer_still_there)
        };
        if !has_any {
            self.glances = None;
            if self.ext_drawer.take().is_some() {
                self.sync_covered(cx);
            }
            return;
        }
        if !drawer_still_there {
            self.ext_drawer = None;
            self.sync_covered(cx);
        }
        if self.glances.is_none() {
            let artifact = self.artifact;
            self.glances = Some(
                self.hub
                    .read(cx)
                    .board
                    .shows(GetArtifactGlances { artifact }),
            );
        }
    }

    fn open_extension(&mut self, extension: String, name: String, cx: &mut Context<Self>) {
        if self
            .ext_drawer
            .as_ref()
            .is_some_and(|d| d.extension == extension)
        {
            self.close_extension(cx);
            return;
        }
        self.history_open = false;
        self.source_open = false;
        let board = &self.hub.read(cx).board;
        self.ext_drawer = Some(ArtifactExtensionDrawer::open(
            board,
            self.artifact,
            extension,
            name,
        ));
        self.sync_covered(cx);
        self.push_inspect_state(cx);
        cx.notify();
    }

    fn close_extension(&mut self, cx: &mut Context<Self>) {
        self.ext_drawer = None;
        self.sync_covered(cx);
        self.push_inspect_state(cx);
        cx.notify();
    }

    fn diagnostics_for_latest(&self, cx: &App) -> Vec<ArtifactDiagnostic> {
        let Some(gateway) = self.gateway_id(cx) else {
            return Vec::new();
        };
        let hub = self.hub.read(cx);
        let Some(entry) = hub.board.artifacts().entry(gateway, self.artifact) else {
            return Vec::new();
        };
        let latest = entry
            .summary
            .as_ref()
            .map(|s| s.latest_version)
            .or(self.loaded_version)
            .unwrap_or(entry.confirmed_version);
        entry
            .diagnostics
            .iter()
            .filter(|d| d.version == latest)
            .cloned()
            .collect()
    }

    fn open_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.source_open = false;
        self.ext_drawer = None;
        self.history_open = true;
        self.sync_covered(cx);
        self.push_inspect_state(cx);
        self.fetch_versions(window, cx);
        cx.notify();
    }

    fn close_history(&mut self, cx: &mut Context<Self>) {
        self.history_open = false;
        self.sync_covered(cx);
        self.push_inspect_state(cx);
        cx.notify();
    }

    fn open_source(&mut self, cx: &mut Context<Self>) {
        self.history_open = false;
        self.ext_drawer = None;
        self.source_open = true;
        if self.source_file.is_none() {
            self.source_file = Some(meh_proto::artifact::INDEX_HTML.to_owned());
        }
        self.sync_covered(cx);
        self.push_inspect_state(cx);
        cx.notify();
    }

    fn close_source(&mut self, cx: &mut Context<Self>) {
        self.source_open = false;
        self.sync_covered(cx);
        self.push_inspect_state(cx);
        cx.notify();
    }

    fn fetch_versions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            self.versions_error = Some("Not connected to gateway".to_owned());
            cx.notify();
            return;
        };
        let artifact = self.artifact;
        self.versions_loading = true;
        self.versions_error = None;
        cx.notify();
        self._versions_task = Some(cx.spawn_in(window, async move |this, cx| {
            let res = link.tell(ListArtifactVersions { artifact }).await;
            let _ = this.update(cx, |this, cx| {
                this.versions_loading = false;
                match res {
                    Ok(reply) => {
                        this.versions = reply.versions;
                        this.versions_error = None;
                    }
                    Err(err) => {
                        this.versions_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        }));
    }

    fn start_preview(&mut self, version: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            cx.emit(CardEvent::Cant("Not connected to gateway.".to_owned()));
            return;
        };
        let gateway = link.paired().gateway;
        let known_hashes = self
            .hub
            .read(cx)
            .board
            .artifacts()
            .known_hashes_for(gateway, self.artifact);
        let artifact = self.artifact;
        self.clear_active_eval_for_reload("user opened version preview", cx);
        self.preview_loading = Some(version);
        cx.notify();
        self._preview_task = Some(cx.spawn_in(window, async move |this, cx| {
            let res = link
                .tell(ReadArtifact {
                    artifact,
                    version: Some(version),
                    known_state_rev: None,
                    known_hashes,
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.preview_loading != Some(version) {
                    return;
                }
                this.preview_loading = None;
                match res {
                    Ok(reply) => {
                        let assembled = this.hub.update(cx, |hub, _| {
                            let store = hub.board.artifacts_mut();
                            let files = store.preview_files_from_reply(&reply)?;
                            let live_entry = store.entry(gateway, artifact);
                            let state = if let Some(checkpoint) = &reply.checkpoint_state {
                                checkpoint.clone()
                            } else if let Some(entry) = live_entry
                                && entry.confirmed_schema_version
                                    == reply.version.state_schema_version
                            {
                                entry.confirmed_state.clone()
                            } else {
                                serde_json::json!({})
                            };
                            Some((files, state))
                        });
                        let Some((files, state)) = assembled else {
                            cx.emit(CardEvent::Cant(
                                "Couldn't load files for that version.".to_owned(),
                            ));
                            cx.notify();
                            return;
                        };
                        this.preview = Some(ArtifactPreview {
                            version: reply.version,
                            files,
                            state,
                        });
                        this.history_open = false;
                        this.source_open = false;
                        this.sync_covered(cx);
                        this.mount_preview(window, cx);
                        this.push_inspect_state(cx);
                    }
                    Err(err) => {
                        cx.emit(CardEvent::Cant(err.to_string()));
                    }
                }
                cx.notify();
            });
        }));
    }

    fn mount_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_shown {
            return;
        }
        let Some(gateway) = self.gateway_id(cx) else {
            return;
        };
        let Some(preview) = &self.preview else {
            return;
        };
        let Some(mut summary) = self.summary(cx) else {
            return;
        };
        summary.latest_version = preview.version.version;
        summary.state_schema_version = preview.version.state_schema_version;
        let input = ArtifactViewInput {
            gateway,
            summary,
            files: preview.files.clone(),
            state: preview.state.clone(),
            state_rev: 0,
            state_schema_version: preview.version.state_schema_version,
            pending: 0,
            has_conflict: false,
        };
        let palette = self.palette(cx);
        self.last_palette = Some(palette);
        self.view
            .update(cx, |view, cx| view.show(input, &palette, window, cx));
    }

    fn exit_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preview = None;
        self.preview_loading = None;
        self._preview_task = None;
        self.sync_host_from_store(window, cx);
        self.push_inspect_state(cx);
        cx.notify();
    }

    fn ask_restore(&self, version: ArtifactVersion, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway_id(cx) else {
            return;
        };
        let (latest_version, current_schema_version, current_state_rev) = {
            let hub = self.hub.read(cx);
            let entry = hub.board.artifacts().entry(gateway, self.artifact);
            let summary = entry
                .and_then(|e| e.summary.as_ref())
                .or_else(|| hub.index.artifacts.get(&self.artifact));
            (
                summary.map(|s| s.latest_version).unwrap_or(0),
                entry
                    .map(|e| e.confirmed_schema_version)
                    .or_else(|| summary.map(|s| s.state_schema_version))
                    .unwrap_or(1),
                entry
                    .map(|e| e.confirmed_rev)
                    .or_else(|| summary.map(|s| s.state_rev))
                    .unwrap_or(0),
            )
        };
        let entity = cx.entity();
        cx.emit(CardEvent::ConfirmArtifactRestore(Box::new(
            super::ArtifactRestoreRequest {
                artifact: self.artifact,
                version,
                latest_version,
                current_schema_version,
                current_state_rev,
                on_restored: Rc::new(move |window, cx| {
                    entity.update(cx, |this, cx| {
                        this.preview = None;
                        this.history_open = false;
                        this.sync_covered(cx);
                        this.fetch(window, cx);
                    });
                }),
            },
        )));
    }

    fn open_ask_prompt(&self, title: String, text: String, cx: &mut Context<Self>) {
        let name = self
            .summary(cx)
            .map(|s| s.name)
            .unwrap_or_else(|| "Artifact".to_owned());
        cx.emit(CardEvent::OpenArtifactPrompt {
            thread: self.thread,
            origin: ArtifactMessageOrigin {
                artifact: self.artifact,
                name,
            },
            text,
            title,
        });
    }

    fn export_html(&self, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway_id(cx) else {
            cx.emit(CardEvent::Cant("Not connected to gateway.".to_owned()));
            return;
        };
        let Some(summary) = self.summary(cx) else {
            cx.emit(CardEvent::Cant("Artifact is still loading.".to_owned()));
            return;
        };
        let (files, state) = if let Some(preview) = &self.preview {
            (preview.files.clone(), preview.state.clone())
        } else {
            let loaded = self.hub.update(cx, |hub, _| {
                let store = hub.board.artifacts_mut();
                let files = store.bundle_files(gateway, self.artifact)?;
                let state = store
                    .entry(gateway, self.artifact)
                    .map(|e| e.optimistic_state())
                    .unwrap_or_else(|| serde_json::json!({}));
                Some((files, state))
            });
            let Some((files, state)) = loaded else {
                cx.emit(CardEvent::Cant(
                    "Artifact files are not loaded yet.".to_owned(),
                ));
                return;
            };
            (files, state)
        };
        cx.emit(CardEvent::ExportArtifactHtml {
            summary,
            files,
            state,
        });
    }

    fn gateway_id(&self, cx: &App) -> Option<DeviceId> {
        self.hub
            .read(cx)
            .board
            .link
            .as_ref()
            .map(|link| link.paired().gateway)
    }

    fn summary(&self, cx: &App) -> Option<ArtifactSummary> {
        if let Some(gateway) = self.gateway_id(cx)
            && let Some(entry) = self
                .hub
                .read(cx)
                .board
                .artifacts()
                .entry(gateway, self.artifact)
            && let Some(summary) = &entry.summary
        {
            return Some(summary.clone());
        }
        self.hub
            .read(cx)
            .index
            .artifacts
            .get(&self.artifact)
            .cloned()
    }

    fn palette(&self, cx: &App) -> meh_client::theme::ThemePalette {
        let look = look(cx);
        if self.in_tab {
            look.its
        } else {
            look.on_panel().its
        }
    }

    fn sync_theme(&mut self, cx: &mut Context<Self>) {
        let palette = self.palette(cx);
        if self.last_palette == Some(palette) {
            return;
        }
        self.last_palette = Some(palette);
        self.view.update(cx, |view, cx| view.set_look(&palette, cx));
    }

    fn shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_shown {
            return;
        }
        self.is_shown = true;
        self.last_palette = None;
        self.last_pushed_state_gen = None;
        self.last_pushed_topics_gen = None;
        self.view.update(cx, |view, cx| view.resume(cx));
        self.sync_theme(cx);
        self.start_follow(window, cx);
        self.start_inspect(window, cx);
        self.sync_ext_glances(cx);
        if self.preview.is_some() {
            self.mount_preview(window, cx);
        } else if self.loaded_version.is_none() && !self.deleted {
            self.fetch(window, cx);
        } else {
            self.sync_host_from_store(window, cx);
            self.push_subscribed_topics(true, cx);
        }
        self.push_inspect_state(cx);
        self.drain_mutations(cx);
    }

    fn hidden(&mut self, cx: &mut Context<Self>) {
        if !self.is_shown {
            return;
        }
        self.is_shown = false;
        self.glances = None;
        self._follow_task = None;
        self._inspect_task = None;
        self._eval_timeout_task = None;
        self._eval_snapshot_task = None;
        self._drain_task = None;
        self._drain_retry_task = None;
        self.draining = false;
        self.drain_retries = 0;
        if let Some(active) = self.active_eval.take() {
            self.view.update(cx, |view, cx| {
                view.end_capture(cx);
                view.cancel_eval(cx);
            });
            self.send_eval_reply(
                active.eval_id,
                ClientEvalReply::Indeterminate {
                    reason: "frame hidden while inspection was running".to_owned(),
                },
                cx,
            );
            if active.ran_script {
                self.view.update(cx, |view, cx| view.recreate_web(cx));
            }
        }
        self.inspect_seq = self.inspect_seq.saturating_add(1);
        self.inspect_state.send_replace(ArtifactInspectState {
            version: self.loaded_version.unwrap_or(0),
            visible: false,
            eval_allowed: self.eval_allowed,
            seq: self.inspect_seq,
        });
        if let Some((gateway, sub_id)) = self.subscription.take() {
            self.hub.update(cx, |hub, _| {
                hub.board
                    .artifacts_mut()
                    .unsubscribe(gateway, self.artifact, sub_id);
            });
        }
        self.view.update(cx, |view, cx| view.pause(cx));
    }

    fn reconnected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_shown {
            return;
        }
        self.start_follow(window, cx);
        self.start_inspect(window, cx);
        self.sync_ext_glances(cx);
        self.fetch(window, cx);
        self.drain_mutations(cx);
    }

    fn clear_active_eval_for_reload(&mut self, reason: &str, cx: &mut Context<Self>) {
        self._eval_timeout_task = None;
        self._eval_snapshot_task = None;
        if let Some(active) = self.active_eval.take() {
            self.view.update(cx, |view, cx| {
                view.end_capture(cx);
                view.cancel_eval(cx);
            });
            self.send_eval_reply(
                active.eval_id,
                ClientEvalReply::Indeterminate {
                    reason: reason.to_owned(),
                },
                cx,
            );
        }
    }

    fn current_inspect_state(&self, cx: &App) -> ArtifactInspectState {
        ArtifactInspectState {
            version: self
                .view
                .read(cx)
                .displayed_version(cx)
                .or(self.loaded_version)
                .unwrap_or(0),
            visible: self.is_shown
                && !self.deleted
                && self.preview.is_none()
                && !self.history_open
                && !self.source_open
                && self.view.read(cx).is_visible(cx),
            eval_allowed: self.eval_allowed && self.preview.is_none(),
            seq: self.inspect_seq,
        }
    }

    fn push_inspect_state(&mut self, cx: &mut Context<Self>) {
        self.inspect_seq = self.inspect_seq.saturating_add(1);
        let state = self.current_inspect_state(cx);
        self.inspect_state.send_replace(state);
        if !self.is_shown {
            return;
        }
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            return;
        };
        let req = UpdateArtifactFrame {
            artifact: self.artifact,
            frame_id: self.frame_id.clone(),
            seq: state.seq,
            version: state.version,
            visible: state.visible,
            eval_allowed: state.eval_allowed,
        };
        cx.spawn(async move |_, _| {
            let _ = link.tell(req).await;
        })
        .detach();
    }

    fn send_eval_reply(&self, eval_id: String, reply: ClientEvalReply, cx: &mut Context<Self>) {
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            return;
        };
        let req = ReplyArtifactEval {
            artifact: self.artifact,
            eval_id,
            frame_id: self.frame_id.clone(),
            reply,
        };
        cx.spawn(async move |_, _| {
            let _ = link.tell(req).await;
        })
        .detach();
    }

    fn start_inspect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            return;
        };
        let state = self.current_inspect_state(cx);
        self.inspect_state.send_replace(state);
        let rx = self.inspect_state.subscribe();
        let mut following =
            link.inspect_artifact(self.artifact, self.frame_id.clone(), self.thread, rx);
        self._inspect_task = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = following.news.recv().await {
                let keep_going = this.update_in(cx, |this, window, cx| {
                    this.handle_inspect_event(event, window, cx);
                    this.is_shown
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn handle_inspect_event(
        &mut self,
        event: ArtifactInspectEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ArtifactInspectEvent::EvalPending {
            eval_id,
            agent_name,
            ..
        } = event;
        if !self.eval_allowed
            || !self.is_shown
            || self.deleted
            || self.preview.is_some()
            || self.history_open
            || self.source_open
            || !self.view.read(cx).is_visible(cx)
            || self.active_eval.is_some()
        {
            return;
        }
        let Some(version) = self.loaded_version else {
            return;
        };
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            return;
        };
        let artifact = self.artifact;
        let frame_id = self.frame_id.clone();
        cx.spawn_in(window, async move |this, cx| {
            let claimed = link
                .tell(ClaimArtifactEval {
                    artifact,
                    eval_id: eval_id.clone(),
                    frame_id,
                    version,
                })
                .await;
            let Ok(reply) = claimed else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.eval_allowed || !this.is_shown || this.deleted {
                    this.send_eval_reply(eval_id, ClientEvalReply::StoppedByUser, cx);
                    return;
                }
                if this.preview.is_some()
                    || this.history_open
                    || this.source_open
                    || this.loaded_version != Some(version)
                    || !this.view.read(cx).is_visible(cx)
                {
                    this.send_eval_reply(
                        eval_id,
                        ClientEvalReply::Indeterminate {
                            reason: "frame reloaded, previewed, or closed before script ran"
                                .to_owned(),
                        },
                        cx,
                    );
                    return;
                }
                let wait_ms = reply.remaining_ms.min(MAX_EVAL_TIMEOUT_MS);
                if wait_ms < 50 {
                    this.send_eval_reply(
                        eval_id,
                        ClientEvalReply::Indeterminate {
                            reason: "evaluation deadline expired before script ran".to_owned(),
                        },
                        cx,
                    );
                    return;
                }
                let start_timeout =
                    |this: &mut ArtifactCardView,
                     timed_eval: String,
                     window: &mut Window,
                     cx: &mut Context<ArtifactCardView>| {
                        this._eval_timeout_task =
                            Some(cx.spawn_in(window, async move |this, cx| {
                                cx.background_executor()
                                    .timer(Duration::from_millis(wait_ms))
                                    .await;
                                let _ = this.update_in(cx, |this, window, cx| {
                                    if this
                                        .active_eval
                                        .as_ref()
                                        .is_some_and(|a| a.eval_id == timed_eval)
                                    {
                                        let ran_script =
                                            this.active_eval.take().is_some_and(|a| a.ran_script);
                                        this._eval_snapshot_task = None;
                                        this.view.update(cx, |v, cx| {
                                            v.end_capture(cx);
                                            v.cancel_eval(cx);
                                        });
                                        this.send_eval_reply(
                                            timed_eval,
                                            ClientEvalReply::Indeterminate {
                                                reason: "frame timed out while running inspection"
                                                    .to_owned(),
                                            },
                                            cx,
                                        );
                                        if ran_script {
                                            this.view.update(cx, |v, cx| v.recreate_web(cx));
                                            this.sync_host_from_store(window, cx);
                                            this.push_inspect_state(cx);
                                        }
                                        cx.notify();
                                    }
                                });
                            }));
                    };
                if reply.script.trim().is_empty() && reply.screenshot {
                    this.active_eval = Some(ActiveEval {
                        eval_id: eval_id.clone(),
                        agent_name,
                        wants_screenshot: true,
                        ran_script: false,
                    });
                    start_timeout(this, eval_id.clone(), window, cx);
                    this.capture_eval_snapshot(eval_id, serde_json::Value::Null, window, cx);
                    cx.notify();
                    return;
                }
                match this.view.update(cx, |view, cx| {
                    view.start_eval(eval_id.clone(), reply.script, cx)
                }) {
                    Ok(()) => {
                        this.active_eval = Some(ActiveEval {
                            eval_id: eval_id.clone(),
                            agent_name,
                            wants_screenshot: reply.screenshot,
                            ran_script: true,
                        });
                        start_timeout(this, eval_id, window, cx);
                        cx.notify();
                    }
                    Err(why) => {
                        this.send_eval_reply(
                            eval_id,
                            ClientEvalReply::Indeterminate {
                                reason: why.to_owned(),
                            },
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    fn capture_eval_snapshot(
        &mut self,
        eval_id: String,
        value: serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.view.update(cx, |view, cx| view.begin_capture(cx));
        let Some(rx) = self.view.read(cx).snapshot_png(cx) else {
            self.view.update(cx, |view, cx| view.end_capture(cx));
            self._eval_timeout_task = None;
            self._eval_snapshot_task = None;
            if self
                .active_eval
                .as_ref()
                .is_some_and(|a| a.eval_id == eval_id)
            {
                self.active_eval = None;
            }
            self.send_eval_reply(
                eval_id,
                ClientEvalReply::Error {
                    message: "artifact webview is not mounted for screenshot".to_owned(),
                },
                cx,
            );
            cx.notify();
            return;
        };
        self._eval_snapshot_task = Some(cx.spawn_in(window, async move |this, cx| {
            let captured = rx.await;
            let encoded = match captured {
                Ok(Ok(raw)) => {
                    cx.background_executor()
                        .spawn(async move {
                            meh_app_web::web::cap_png_bytes(raw).map(|png| STANDARD.encode(png))
                        })
                        .await
                }
                Ok(Err(message)) => Err(message),
                Err(_) => Err("screenshot capture was cancelled".to_owned()),
            };
            let _ = this.update(cx, |this, cx| {
                this.view.update(cx, |view, cx| view.end_capture(cx));
                if !this
                    .active_eval
                    .as_ref()
                    .is_some_and(|a| a.eval_id == eval_id)
                {
                    return;
                }
                this._eval_timeout_task = None;
                this._eval_snapshot_task = None;
                this.active_eval = None;
                let reply = match encoded {
                    Ok(b64) => ClientEvalReply::Ok {
                        value,
                        screenshot_png_base64: Some(b64),
                    },
                    Err(message) => ClientEvalReply::Error { message },
                };
                this.send_eval_reply(eval_id, reply, cx);
                cx.notify();
            });
        }));
    }

    fn stop_inspection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.eval_allowed = false;
        let artifact = self.artifact;
        self.hub.update(cx, |hub, _| {
            hub.board.artifacts_mut().set_eval_paused(artifact, true);
        });
        self._eval_timeout_task = None;
        self._eval_snapshot_task = None;
        let running = self.active_eval.take();
        self.push_inspect_state(cx);
        if let Some(active) = running {
            self.view.update(cx, |view, cx| {
                view.end_capture(cx);
                view.cancel_eval(cx);
            });
            self.send_eval_reply(active.eval_id, ClientEvalReply::StoppedByUser, cx);
            if active.ran_script {
                self.view.update(cx, |view, cx| view.recreate_web(cx));
                self.sync_host_from_store(window, cx);
                self.push_inspect_state(cx);
            }
        }
        cx.notify();
    }

    fn resume_inspection(&mut self, cx: &mut Context<Self>) {
        self.eval_allowed = true;
        let artifact = self.artifact;
        self.hub.update(cx, |hub, _| {
            hub.board.artifacts_mut().set_eval_paused(artifact, false);
        });
        self.push_inspect_state(cx);
        cx.notify();
    }

    fn fetch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            self.error = Some("Not connected to gateway".to_owned());
            cx.notify();
            return;
        };
        let gateway = link.paired().gateway;
        let known_hashes = self
            .hub
            .read(cx)
            .board
            .artifacts()
            .known_hashes_for(gateway, self.artifact);
        let artifact = self.artifact;
        self.fetch_seq = self.fetch_seq.wrapping_add(1);
        let req_seq = self.fetch_seq;
        self.loading = true;
        self.error = None;
        cx.notify();
        self._fetch_task = Some(cx.spawn_in(window, async move |this, cx| {
            let reply = link
                .tell(ReadArtifact {
                    artifact,
                    version: None,
                    known_state_rev: None,
                    known_hashes,
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.fetch_seq != req_seq {
                    return;
                }
                this.loading = false;
                if this.deleted {
                    return;
                }
                match reply {
                    Ok(reply) => {
                        this.deleted = false;
                        this.error = None;
                        let version_changed = this
                            .loaded_version
                            .is_some_and(|prev| prev != reply.summary.latest_version);
                        if version_changed {
                            this.clear_active_eval_for_reload(
                                "artifact updated to a new version",
                                cx,
                            );
                        }
                        this.loaded_version = Some(reply.summary.latest_version);
                        this.last_pushed_sandboxed = Some(reply.summary.is_sandboxed);
                        this.hub.update(cx, |hub, _| {
                            hub.board
                                .artifacts_mut()
                                .apply_read_reply(gateway, artifact, reply);
                        });
                        if this.is_shown {
                            this.sync_host_from_store(window, cx);
                            this.drain_mutations(cx);
                        }
                    }
                    Err(err) => {
                        if matches!(
                            err,
                            meh_link::client::ClientError::Refused {
                                code: meh_link::api::ErrorCode::Gone,
                                ..
                            }
                        ) {
                            this.deleted = true;
                        } else {
                            this.error = Some(err.to_string());
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    fn start_follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            return;
        };
        if let Some((prev_gw, prev_id)) = self.subscription.take() {
            self.hub.update(cx, |hub, _| {
                hub.board
                    .artifacts_mut()
                    .unsubscribe(prev_gw, self.artifact, prev_id);
            });
        }
        let gateway = link.paired().gateway;
        let artifact = self.artifact;
        let sub_id = self.hub.update(cx, |hub, _| {
            hub.board.artifacts_mut().subscribe(gateway, artifact)
        });
        self.subscription = Some((gateway, sub_id));
        let mut following = link.follow_artifact(artifact);
        self._follow_task = Some(cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = following.news.recv().await {
                let keep_going = this.update_in(cx, |this, window, cx| {
                    let is_deleted = matches!(event, ArtifactEvent::Deleted);
                    let result = this.hub.update(cx, |hub, cx| {
                        let res = hub
                            .board
                            .artifacts_mut()
                            .apply_event(gateway, artifact, sub_id, event);
                        if matches!(res, ApplyEventResult::Applied(_)) {
                            cx.notify();
                        }
                        res
                    });
                    match result {
                        ApplyEventResult::StaleSubscription => false,
                        ApplyEventResult::Ignored => true,
                        ApplyEventResult::Applied(delta) => {
                            if delta.deleted || is_deleted {
                                this.deleted = true;
                                this.loading = false;
                                this.fetch_seq = this.fetch_seq.wrapping_add(1);
                                this._fetch_task = None;
                                this._drain_task = None;
                                this._drain_retry_task = None;
                                this.draining = false;
                                this.clear_active_eval_for_reload("artifact deleted", cx);
                                this.view.update(cx, |view, cx| view.unload(cx));
                                cx.notify();
                                return false;
                            }
                            if delta.reload_content {
                                this.fetch(window, cx);
                            } else if delta.state_changed {
                                this.push_state_to_host(cx);
                            }
                            cx.notify();
                            true
                        }
                    }
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn sync_host_from_store(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_shown || self.preview.is_some() {
            return;
        }
        let Some(gateway) = self.gateway_id(cx) else {
            return;
        };
        let Some((input, state_gen)) = self.hub.update(cx, |hub, _| {
            let store = hub.board.artifacts_mut();
            let files = store.bundle_files(gateway, self.artifact)?;
            let entry = store.entry(gateway, self.artifact)?;
            let summary = entry.summary.clone()?;
            let state_gen = entry.state_generation;
            Some((
                ArtifactViewInput {
                    gateway,
                    summary,
                    files,
                    state: entry.optimistic_state(),
                    state_rev: entry.confirmed_rev,
                    state_schema_version: entry.confirmed_schema_version,
                    pending: entry.pending.len(),
                    has_conflict: entry.conflict().is_some(),
                },
                state_gen,
            ))
        }) else {
            return;
        };
        let palette = self.palette(cx);
        self.last_palette = Some(palette);
        self.last_pushed_state_gen = Some(state_gen);
        self.last_pushed_sandboxed = Some(input.summary.is_sandboxed);
        self.view
            .update(cx, |view, cx| view.show(input, &palette, window, cx));
    }

    fn push_state_to_host(&mut self, cx: &mut Context<Self>) {
        if self.preview.is_some() {
            return;
        }
        let Some(gateway) = self.gateway_id(cx) else {
            return;
        };
        let snapshot = {
            let hub = self.hub.read(cx);
            let Some(entry) = hub.board.artifacts().entry(gateway, self.artifact) else {
                return;
            };
            if self.last_pushed_state_gen == Some(entry.state_generation) {
                return;
            }
            (
                entry.state_generation,
                entry.optimistic_state(),
                entry.confirmed_rev,
                entry.confirmed_schema_version,
                entry.pending.len(),
                entry.conflict().is_some(),
            )
        };
        self.last_pushed_state_gen = Some(snapshot.0);
        self.view.update(cx, |view, cx| {
            view.with_host(cx, |host| {
                host.update_state(snapshot.1, snapshot.2, snapshot.3, snapshot.4, snapshot.5);
            });
        });
    }

    fn push_subscribed_topics(&mut self, force: bool, cx: &mut Context<Self>) {
        let index_gen = self.hub.read(cx).index.generation();
        if !force && self.last_pushed_topics_gen == Some(index_gen) {
            return;
        }
        let topics = self
            .view
            .update(cx, |view, cx| view.with_host(cx, |h| h.subscribed_topics()))
            .unwrap_or_default();
        self.last_pushed_topics_gen = Some(index_gen);
        if topics.is_empty() {
            return;
        }
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let results: Vec<(
            meh_proto::ui::artifact::ArtifactQueryTopic,
            meh_proto::ui::artifact::ArtifactTopicData,
        )> = {
            let hub = self.hub.read(cx);
            let Some(summary) = hub.index.artifacts.get(&self.artifact).cloned() else {
                return;
            };
            let ctx = context_from_index(&hub.index, summary, self.thread);
            topics
                .into_iter()
                .map(|topic| (topic, query_topic_default(&hub.index, &ctx, topic, now_ms)))
                .collect()
        };
        self.view.update(cx, |view, cx| {
            view.with_host(cx, |host| {
                for (topic, data) in results {
                    host.push_topic(topic, data);
                }
            });
        });
    }

    fn drain_mutations(&mut self, cx: &mut Context<Self>) {
        if self.draining {
            return;
        }
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            return;
        };
        let gateway = link.paired().gateway;
        let artifact = self.artifact;
        let owner = self.subscription.map(|(_, id)| id);
        let next = self.hub.update(cx, |hub, _| {
            hub.board
                .artifacts_mut()
                .next_mutation_to_send(gateway, artifact, owner)
        });
        let Some(mutation) = next else {
            return;
        };
        self.draining = true;
        self._drain_task = Some(cx.spawn(async move |this, cx| {
            let mut current = Some(mutation);
            while let Some(mutation) = current {
                let op_id = mutation.operation_id.clone();
                let res = link.tell(MutateArtifactState { artifact, mutation }).await;
                let step = this.update(cx, |this, cx| {
                    match res {
                        Ok(outcome) => {
                            this.drain_retries = 0;
                            this._drain_retry_task = None;
                            let is_conflict =
                                matches!(outcome, StateMutationOutcome::Conflict { .. });
                            this.hub.update(cx, |hub, _| {
                                hub.board
                                    .artifacts_mut()
                                    .finish_mutation_outcome(gateway, artifact, &op_id, outcome);
                            });
                            this.push_state_to_host(cx);
                            cx.notify();
                            if is_conflict {
                                this.draining = false;
                                return None;
                            }
                        }
                        Err(err) => {
                            let is_transport = err.is_no_answer();
                            this.hub.update(cx, |hub, _| {
                                if is_transport {
                                    hub.board
                                        .artifacts_mut()
                                        .finish_mutation_transport_error(gateway, artifact, &op_id);
                                } else {
                                    hub.board.artifacts_mut().finish_mutation_rejected(
                                        gateway,
                                        artifact,
                                        &op_id,
                                        err.to_string(),
                                    );
                                }
                            });
                            this.push_state_to_host(cx);
                            this.draining = false;
                            if is_transport && this.is_shown {
                                let delay_secs = match this.drain_retries {
                                    0 => 2,
                                    1 => 5,
                                    _ => 15,
                                };
                                this.drain_retries = this.drain_retries.saturating_add(1);
                                this._drain_retry_task = Some(cx.spawn(async move |this, cx| {
                                    cx.background_executor()
                                        .timer(Duration::from_secs(delay_secs))
                                        .await;
                                    let _ = this.update(cx, |this, cx| {
                                        this._drain_retry_task = None;
                                        if this.is_shown && !this.deleted {
                                            this.drain_mutations(cx);
                                        }
                                    });
                                }));
                            }
                            cx.notify();
                            return None;
                        }
                    }
                    let owner = this.subscription.map(|(_, id)| id);
                    let next = this.hub.update(cx, |hub, _| {
                        hub.board
                            .artifacts_mut()
                            .next_mutation_to_send(gateway, artifact, owner)
                    });
                    if next.is_none() {
                        this.draining = false;
                    }
                    next
                });
                match step {
                    Ok(next) => current = next,
                    Err(_) => break,
                }
            }
        }));
    }

    fn resolve_use_latest(&mut self, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway_id(cx) else {
            return;
        };
        self.hub.update(cx, |hub, _| {
            hub.board
                .artifacts_mut()
                .resolve_use_latest(gateway, self.artifact);
        });
        self.push_state_to_host(cx);
        cx.notify();
    }

    fn resolve_retry_mine(&mut self, cx: &mut Context<Self>) {
        let Some(gateway) = self.gateway_id(cx) else {
            return;
        };
        let res = self.hub.update(cx, |hub, _| {
            hub.board
                .artifacts_mut()
                .resolve_retry_mine(gateway, self.artifact)
        });
        if let Err(why) = res {
            cx.emit(CardEvent::Cant(why));
            return;
        }
        self.push_state_to_host(cx);
        self.drain_mutations(cx);
        cx.notify();
    }

    fn run_manage(
        &mut self,
        action: ManageArtifactAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.hub.read(cx).board.link.clone() else {
            return;
        };
        let artifact = self.artifact;
        let is_archive = matches!(action, ManageArtifactAction::Archive);
        let archived_name = self
            .summary(cx)
            .map(|s| s.name)
            .unwrap_or_else(|| "Artifact".to_owned());
        let reload_after = matches!(
            action,
            ManageArtifactAction::RestoreVersion { .. }
                | ManageArtifactAction::RestoreCheckpoint { .. }
                | ManageArtifactAction::RestoreArchived
        );
        cx.spawn_in(window, async move |this, cx| {
            let res = link.tell(ManageArtifact { artifact, action }).await;
            let _ = this.update_in(cx, |this, window, cx| match res {
                Ok(_) => {
                    if is_archive {
                        cx.emit(CardEvent::ArtifactArchived {
                            artifact,
                            name: archived_name,
                        });
                    }
                    if reload_after {
                        this.fetch(window, cx);
                    }
                    cx.notify();
                }
                Err(err) => {
                    cx.emit(CardEvent::Cant(err.to_string()));
                }
            });
        })
        .detach();
    }

    fn reply_ok(frame: &WeakEntity<ArtifactFrame>, req: ArtifactRequestRef, cx: &mut App) {
        let _ = frame.update(cx, |frame, _| frame.resolve(req, None));
    }

    fn reply_err(
        frame: &WeakEntity<ArtifactFrame>,
        req: ArtifactRequestRef,
        why: &str,
        cx: &mut App,
    ) {
        let _ = frame.update(cx, |frame, _| frame.reject(req, why));
    }

    fn handle_action(
        &mut self,
        frame: WeakEntity<ArtifactFrame>,
        action: ArtifactAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ArtifactAction::Loaded => {
                if self.active_eval.is_some() && self.view.read(cx).active_eval_id(cx).is_none() {
                    self.clear_active_eval_for_reload("artifact updated while inspecting", cx);
                }
                self.push_inspect_state(cx);
                cx.notify();
            }
            ArtifactAction::EvalFinished { eval_id, reply } => {
                let wants_screenshot = self
                    .active_eval
                    .as_ref()
                    .is_some_and(|active| active.eval_id == eval_id && active.wants_screenshot);
                if wants_screenshot && let ClientEvalReply::Ok { value, .. } = reply {
                    self.capture_eval_snapshot(eval_id, value, window, cx);
                    return;
                }
                self._eval_timeout_task = None;
                self._eval_snapshot_task = None;
                if self
                    .active_eval
                    .as_ref()
                    .is_some_and(|active| active.eval_id == eval_id)
                {
                    self.active_eval = None;
                }
                self.send_eval_reply(eval_id, reply, cx);
                cx.notify();
            }
            ArtifactAction::StateMutate {
                request: req,
                artifact,
                ops,
            } => {
                if self.preview.is_some() {
                    Self::reply_err(&frame, req, "Previewing an older version (read-only)", cx);
                    return;
                }
                if artifact != self.artifact {
                    Self::reply_err(&frame, req, "Artifact mismatch", cx);
                    return;
                }
                let Some(gateway) = self.gateway_id(cx) else {
                    Self::reply_err(&frame, req, "Not connected to gateway", cx);
                    return;
                };
                let res = self.hub.update(cx, |hub, _| {
                    hub.board
                        .artifacts_mut()
                        .enqueue_mutation(gateway, self.artifact, ops)
                });
                match res {
                    Ok(()) => {
                        let snapshot = {
                            let hub = self.hub.read(cx);
                            hub.board
                                .artifacts()
                                .entry(gateway, self.artifact)
                                .map(|entry| {
                                    serde_json::json!({
                                        "state": entry.optimistic_state(),
                                        "rev": entry.confirmed_rev,
                                        "schemaVersion": entry.confirmed_schema_version,
                                        "pending": entry.pending.len(),
                                        "hasConflict": entry.conflict().is_some(),
                                    })
                                })
                        };
                        let _ = frame.update(cx, |frame, _| frame.resolve(req, snapshot));
                        self.drain_mutations(cx);
                        cx.notify();
                    }
                    Err(why) => {
                        Self::reply_err(&frame, req, &why, cx);
                    }
                }
            }
            ArtifactAction::PrefillComposer {
                request: req,
                artifact,
                name,
                text,
            } => {
                let title = format!("Message from {name}");
                cx.emit(CardEvent::OpenArtifactPrompt {
                    thread: self.thread,
                    origin: ArtifactMessageOrigin { artifact, name },
                    text,
                    title,
                });
                Self::reply_ok(&frame, req, cx);
            }
            ArtifactAction::Query {
                request: req,
                query,
            } => {
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                let result = {
                    let hub = self.hub.read(cx);
                    hub.index
                        .artifacts
                        .get(&self.artifact)
                        .cloned()
                        .map(|summary| {
                            let ctx = context_from_index(&hub.index, summary, self.thread);
                            run_query(&hub.index, &ctx, &query, now_ms)
                        })
                };
                match result {
                    Some(data) => {
                        let _ = frame.update(cx, |frame, _| frame.resolve_topic(req, data));
                    }
                    None => Self::reply_err(&frame, req, "Artifact metadata is not loaded", cx),
                }
            }
            ArtifactAction::Subscribed { .. } => {
                self.push_subscribed_topics(true, cx);
            }
            ArtifactAction::OpenThread {
                request: req,
                thread,
            } => {
                if self.hub.read(cx).index.threads.contains_key(&thread) {
                    cx.emit(CardEvent::OpenThread(thread));
                    Self::reply_ok(&frame, req, cx);
                } else {
                    Self::reply_err(&frame, req, "Thread not found", cx);
                }
            }
            ArtifactAction::OpenArtifact {
                request: req,
                artifact,
            } => {
                if self.hub.read(cx).index.artifacts.contains_key(&artifact) {
                    cx.emit(CardEvent::OpenArtifact(artifact));
                    Self::reply_ok(&frame, req, cx);
                } else {
                    Self::reply_err(&frame, req, "Artifact not found", cx);
                }
            }
            ArtifactAction::OpenFile {
                request: req,
                path,
                line,
            } => {
                let target_thread = self.thread.or_else(|| {
                    let hub = self.hub.read(cx);
                    let summary = hub.index.artifacts.get(&self.artifact)?;
                    let candidate = match summary.scope {
                        ArtifactScope::Thread(t) => Some(t),
                        ArtifactScope::Space(s) => hub.index.spaces.get(&s).map(|sp| sp.thread_id),
                        ArtifactScope::Project(_) | ArtifactScope::Global => None,
                    }?;
                    hub.index
                        .threads
                        .contains_key(&candidate)
                        .then_some(candidate)
                });
                let Some(target_thread) = target_thread else {
                    Self::reply_err(&frame, req, "No thread context to open file", cx);
                    return;
                };
                let target_path = match line {
                    Some(n) => format!("{path}:{n}"),
                    None => path,
                };
                cx.emit(CardEvent::OpenFileIn {
                    thread: target_thread,
                    path: target_path,
                });
                Self::reply_ok(&frame, req, cx);
            }
            ArtifactAction::OpenLink { request: req, url } => {
                let (tx, rx) = tokio::sync::oneshot::channel();
                cx.emit(CardEvent::Confirm {
                    question: format!("Open this link?\n\n{url}"),
                    button: "Open link".to_owned(),
                    reply: std::cell::RefCell::new(Some(tx)),
                });
                cx.spawn(async move |this, cx| {
                    let confirmed = rx.await.is_ok();
                    let _ = this.update(cx, |this, cx| {
                        if confirmed && this.view.read(cx).is_request_current(req, cx) {
                            cx.emit(CardEvent::OpenLink(url));
                            Self::reply_ok(&frame, req, cx);
                        } else {
                            Self::reply_err(&frame, req, "Cancelled", cx);
                        }
                    });
                })
                .detach();
            }
            ArtifactAction::Toast {
                request: req,
                message,
            } => {
                cx.emit(CardEvent::Done(message));
                Self::reply_ok(&frame, req, cx);
            }
            ArtifactAction::Copy { request: req, text } => {
                cx.emit(CardEvent::Copy(text));
                cx.emit(CardEvent::Done("Copied".to_owned()));
                Self::reply_ok(&frame, req, cx);
            }
            ArtifactAction::Download {
                request: req,
                name,
                bytes,
                ..
            } => {
                let home = std::env::home_dir().unwrap_or_default();
                let downloads = home.join("Downloads");
                let starts_in = if downloads.is_dir() { downloads } else { home };
                let asked = cx.prompt_for_new_path(&starts_in, Some(&name));
                cx.spawn_in(window, async move |this, cx| {
                    let chosen = match asked.await {
                        Ok(Ok(path)) => path,
                        _ => None,
                    };
                    let Some(path) = chosen else {
                        let _ = cx.update(|_, cx| Self::reply_err(&frame, req, "Cancelled", cx));
                        return;
                    };
                    let written = cx
                        .background_executor()
                        .spawn(async move { std::fs::write(&path, &bytes) })
                        .await;
                    let _ = this.update(cx, |_, cx| match written {
                        Ok(()) => {
                            Self::reply_ok(&frame, req, cx);
                            cx.emit(CardEvent::Done(format!("Saved {name}")));
                        }
                        Err(err) => {
                            let why = format!("Couldn't save {name}: {err}");
                            Self::reply_err(&frame, req, &why, cx);
                            cx.emit(CardEvent::Cant(why));
                        }
                    });
                })
                .detach();
            }
            ArtifactAction::ReportDiagnostic {
                artifact,
                version,
                message,
                source,
                line,
            } => {
                if self.preview.is_some() {
                    return;
                }
                let Some(link) = self.hub.read(cx).board.link.clone() else {
                    return;
                };
                cx.spawn(async move |_, _| {
                    let _ = link
                        .tell(ReportArtifactDiagnostic {
                            artifact,
                            version,
                            message,
                            source,
                            line,
                        })
                        .await;
                })
                .detach();
            }
            ArtifactAction::KeyDown {
                key,
                shift,
                ctrl,
                alt,
                meta,
            } => {
                cx.emit(CardEvent::KeyFromPage {
                    panel: format!("artifact:{}", self.artifact),
                    key,
                    modifiers: Modifiers {
                        shift,
                        control: ctrl,
                        alt,
                        platform: meta,
                        function: false,
                    },
                });
            }
            ArtifactAction::KeyUp(key) => {
                cx.emit(CardEvent::KeyUpInPage(key));
            }
            ArtifactAction::CoverPressed => {
                cx.emit(CardEvent::CoverPressed);
            }
            ArtifactAction::PointerDown => {
                cx.emit(CardEvent::PagePressed);
            }
        }
    }

    fn thread_can_compose(&self, thread: ThreadId, cx: &App) -> bool {
        let index = &self.hub.read(cx).index;
        let expired = index
            .threads
            .get(&thread)
            .is_some_and(|listed| listed.summary.has_expired());
        !expired && meh_client::spaces::unavailable(index, thread).is_none()
    }

    fn trigger_header_ask(&self, in_tab: bool, cx: &mut Context<Self>) -> bool {
        if self.deleted {
            return false;
        }
        match self.thread {
            Some(thread) if self.thread_can_compose(thread, cx) => {
                if in_tab {
                    return false;
                }
                let name = self
                    .summary(cx)
                    .map(|s| s.name)
                    .unwrap_or_else(|| "Artifact".to_owned());
                cx.emit(CardEvent::ReplyTo {
                    thread,
                    reply_to: meh_proto::event::ReplyTo::artifact(self.artifact, name),
                });
                true
            }
            _ => {
                self.open_ask_prompt("Ask about artifact".to_owned(), String::new(), cx);
                true
            }
        }
    }

    fn shows_header_ask(&self, in_tab: bool, cx: &App) -> bool {
        if self.deleted {
            return false;
        }
        match self.thread {
            Some(thread) if self.thread_can_compose(thread, cx) => !in_tab,
            _ => true,
        }
    }

    fn menu_button(&self, ctx: &RenderCardCtx<'_>, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.deleted {
            return None;
        }
        let summary = self.summary(cx)?;
        let spots = ctx.spots.clone();
        let entity = cx.entity();
        let look_now = look(cx);
        let colours = look_now.its.colours;
        let updating = self.loading && self.loaded_version.is_some() && self.preview.is_none();
        let ext_items: Vec<(String, String, String, String, Option<Tone>)> = {
            let hub = self.hub.read(cx);
            let glance_items = self
                .glances
                .as_ref()
                .and_then(|q| q.now().here().cloned())
                .map(|g| g.items.clone())
                .unwrap_or_default();
            places(&hub.index, Inside::Artifact)
                .map(|place| {
                    let glance = glance_items.iter().find(|g| g.extension == place.extension);
                    let says = glance
                        .map(|g| g.says.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| place.name.clone());
                    let tone = glance.and_then(|g| g.tone);
                    (
                        place.extension.clone(),
                        place.name.clone(),
                        place.icon.clone(),
                        says,
                        tone,
                    )
                })
                .collect()
        };
        let header_ext_btns: Vec<AnyElement> = ext_items
            .iter()
            .take(2)
            .enumerate()
            .map(|(idx, (ext_id, ext_name, icon, says, tone))| {
                let ext_id = ext_id.clone();
                let ext_name = ext_name.clone();
                let is_open = self
                    .ext_drawer
                    .as_ref()
                    .is_some_and(|d| d.extension == ext_id);
                let dot_color = tone.map(|t| match t {
                    Tone::Good => look_now.added,
                    Tone::Warn => look_now.needs_you,
                    Tone::Bad => look_now.failed,
                    Tone::Unknown => look_now.quiet,
                });
                let icon_name = if ui::has_icon(icon) {
                    icon.as_str()
                } else {
                    "globe"
                };
                div()
                    .id(("artifact-header-ext", idx))
                    .named(says.clone())
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .cursor_pointer()
                    .when(is_open, |s| s.bg(rgb(colours.raise_2.0)))
                    .hover(move |s| s.bg(rgb(colours.raise_2.0)))
                    .child(if let Some(color) = dot_color {
                        div()
                            .size(px(6.))
                            .rounded(px(999.))
                            .bg(color)
                            .into_any_element()
                    } else {
                        ui::icon(icon_name)
                            .size(px(13.))
                            .text_color(rgb(colours.quiet.0))
                            .into_any_element()
                    })
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(if dot_color.is_some() || is_open {
                                colours.text.0
                            } else {
                                colours.quiet.0
                            }))
                            .child(says.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_extension(ext_id.clone(), ext_name.clone(), cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let overflow_exts: Vec<(String, String, String)> = ext_items
            .iter()
            .skip(2)
            .map(|(id, name, _, says, _)| (id.clone(), name.clone(), says.clone()))
            .collect();
        let in_tab = ctx.in_tab;
        let ask_btn = self.shows_header_ask(in_tab, cx).then(|| {
            div()
                .id("artifact-header-ask")
                .named("Ask about artifact")
                .h(px(26.))
                .px(px(8.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .gap(px(5.))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(colours.raise_2.0)))
                .child(
                    ui::icon("message-square")
                        .size(px(13.))
                        .text_color(rgb(colours.quiet.0)),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(colours.quiet.0))
                        .child("Ask"),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.trigger_header_ask(in_tab, cx);
                }))
                .into_any_element()
        });
        let menu_btn = div()
            .id("artifact-header-menu")
            .named("Artifact actions")
            .relative()
            .h(px(26.))
            .w(px(26.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(colours.raise_2.0)))
            .child(
                ui::icon("ellipsis")
                    .size(px(15.))
                    .text_color(rgb(colours.quiet.0)),
            )
            .child(spots.record(MENU_SPOT.into()))
            .on_click(cx.listener(move |this, _, _window, cx| {
                let at = spots.menu_from_the_left(MENU_SPOT);
                let mut lines = Vec::new();
                {
                    let entity = entity.clone();
                    lines.push(CardMenuLine {
                        label: "Version history…".to_owned(),
                        icon: Some("rotate-ccw-clock"),
                        project_icon: None,
                        on: this.history_open,
                        danger: false,
                        run: Rc::new(move |window, cx| {
                            entity.update(cx, |this, cx| {
                                this.open_history(window, cx);
                            });
                        }),
                    });
                }
                {
                    let entity = entity.clone();
                    lines.push(CardMenuLine {
                        label: "View source".to_owned(),
                        icon: Some("code"),
                        project_icon: None,
                        on: this.source_open,
                        danger: false,
                        run: Rc::new(move |_, cx| {
                            entity.update(cx, |this, cx| {
                                this.open_source(cx);
                            });
                        }),
                    });
                }
                {
                    let entity = entity.clone();
                    lines.push(CardMenuLine {
                        label: "Export HTML…".to_owned(),
                        icon: Some("download"),
                        project_icon: None,
                        on: false,
                        danger: false,
                        run: Rc::new(move |_, cx| {
                            entity.update(cx, |this, cx| {
                                this.export_html(cx);
                            });
                        }),
                    });
                }
                for (ext_id, ext_name, says) in &overflow_exts {
                    let entity = entity.clone();
                    let ext_id = ext_id.clone();
                    let ext_name = ext_name.clone();
                    let is_open = this
                        .ext_drawer
                        .as_ref()
                        .is_some_and(|d| d.extension == ext_id);
                    lines.push(CardMenuLine {
                        label: says.clone(),
                        icon: None,
                        project_icon: None,
                        on: is_open,
                        danger: false,
                        run: Rc::new(move |_, cx| {
                            let (ext_id, ext_name) = (ext_id.clone(), ext_name.clone());
                            entity.update(cx, |this, cx| {
                                this.open_extension(ext_id, ext_name, cx);
                            });
                        }),
                    });
                }
                if let ArtifactScope::Thread(scope_thread) = summary.scope {
                    let target =
                        this.hub
                            .read(cx)
                            .index
                            .threads
                            .get(&scope_thread)
                            .and_then(|listed| {
                                listed
                                    .target
                                    .space()
                                    .map(|id| (ArtifactScope::Space(id), "Keep in space"))
                                    .or_else(|| {
                                        listed.target.project().map(|id| {
                                            (ArtifactScope::Project(id), "Keep in project")
                                        })
                                    })
                            });
                    if let Some((target, label)) = target {
                        let entity = entity.clone();
                        lines.push(CardMenuLine {
                            label: label.to_owned(),
                            icon: Some("bookmark"),
                            project_icon: None,
                            on: false,
                            danger: false,
                            run: Rc::new(move |window, cx| {
                                entity.update(cx, |this, cx| {
                                    this.run_manage(
                                        ManageArtifactAction::Promote { target },
                                        window,
                                        cx,
                                    );
                                });
                            }),
                        });
                    }
                }
                if can_keep_globally(&this.hub.read(cx).index, &summary) {
                    let entity = entity.clone();
                    lines.push(CardMenuLine {
                        label: "Keep globally".to_owned(),
                        icon: Some("globe"),
                        project_icon: None,
                        on: false,
                        danger: false,
                        run: Rc::new(move |window, cx| {
                            entity.update(cx, |this, cx| {
                                this.run_manage(
                                    ManageArtifactAction::Promote {
                                        target: ArtifactScope::Global,
                                    },
                                    window,
                                    cx,
                                );
                            });
                        }),
                    });
                }
                {
                    let entity = entity.clone();
                    let is_pinned = this
                        .hub
                        .read(cx)
                        .index
                        .state
                        .artifacts_pinned
                        .get(&this.artifact)
                        == Some(&true);
                    let artifact = this.artifact;
                    lines.push(CardMenuLine {
                        label: if is_pinned {
                            "Unpin from sidebar".to_owned()
                        } else {
                            "Pin to sidebar".to_owned()
                        },
                        icon: Some(if is_pinned { "pin-off" } else { "pin" }),
                        project_icon: None,
                        on: is_pinned,
                        danger: false,
                        run: Rc::new(move |_, cx| {
                            entity.update(cx, |_, cx| {
                                cx.emit(CardEvent::PinArtifact {
                                    artifact,
                                    pinned: !is_pinned,
                                });
                            });
                        }),
                    });
                }
                {
                    let entity = entity.clone();
                    lines.push(CardMenuLine {
                        label: "Reload".to_owned(),
                        icon: Some("refresh-cw"),
                        project_icon: None,
                        on: false,
                        danger: false,
                        run: Rc::new(move |window, cx| {
                            entity.update(cx, |this, cx| {
                                this.clear_active_eval_for_reload("artifact reloaded by user", cx);
                                this.view.update(cx, |v, cx| v.reload(cx));
                                this.fetch(window, cx);
                            });
                        }),
                    });
                }
                {
                    let entity = entity.clone();
                    let eval_allowed = this.eval_allowed;
                    lines.push(CardMenuLine {
                        label: if eval_allowed {
                            "Pause inspection".to_owned()
                        } else {
                            "Resume inspection".to_owned()
                        },
                        icon: Some(if eval_allowed { "eye-off" } else { "eye" }),
                        project_icon: None,
                        on: !eval_allowed,
                        danger: false,
                        run: Rc::new(move |window, cx| {
                            entity.update(cx, |this, cx| {
                                if eval_allowed {
                                    this.stop_inspection(window, cx);
                                } else {
                                    this.resume_inspection(cx);
                                }
                            });
                        }),
                    });
                }
                {
                    let entity = entity.clone();
                    let is_archived = summary.archived_at_ms.is_some();
                    lines.push(CardMenuLine {
                        label: if is_archived {
                            "Restore artifact".to_owned()
                        } else {
                            "Archive".to_owned()
                        },
                        icon: Some(if is_archived { "undo-2" } else { "archive" }),
                        project_icon: None,
                        on: false,
                        danger: false,
                        run: Rc::new(move |window, cx| {
                            entity.update(cx, |this, cx| {
                                let action = if is_archived {
                                    ManageArtifactAction::RestoreArchived
                                } else {
                                    ManageArtifactAction::Archive
                                };
                                this.run_manage(action, window, cx);
                            });
                        }),
                    });
                }
                {
                    let entity = entity.clone();
                    let artifact = this.artifact;
                    let name = summary.name.clone();
                    lines.push(CardMenuLine {
                        label: "Delete…".to_owned(),
                        icon: Some("trash"),
                        project_icon: None,
                        on: false,
                        danger: true,
                        run: Rc::new(move |_, cx| {
                            let name = name.clone();
                            entity.update(cx, |_, cx| {
                                cx.emit(CardEvent::DeleteArtifact { artifact, name });
                            });
                        }),
                    });
                }
                cx.emit(CardEvent::ShowMenu {
                    title: "",
                    at,
                    lines,
                });
            }));
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .when(updating, |row| {
                    row.child(
                        div()
                            .px(px(7.))
                            .py(px(2.))
                            .rounded(px(999.))
                            .bg(rgb(colours.raise.0))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(div().size(px(5.)).rounded(px(999.)).bg(rgb(colours.ring.0)))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(colours.quiet.0))
                                    .child("Updating"),
                            ),
                    )
                })
                .children(header_ext_btns)
                .children(ask_btn)
                .child(menu_btn)
                .into_any_element(),
        )
    }

    fn render_preview_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let preview = self.preview.as_ref()?;
        let version = preview.version.clone();
        let ver_num = version.version;
        let look_now = look(cx);
        let colours = look_now.its.colours;
        Some(
            div()
                .w_full()
                .px(px(14.))
                .py(px(8.))
                .bg(rgb(colours.raise.0))
                .border_b_1()
                .border_color(look_now.line)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(colours.text.0))
                        .child(format!("Previewing v{ver_num} · Read-only")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("artifact-preview-back")
                                .named("Back to latest")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(button_ground(&look_now))
                                .hover(move |s| s.bg(button_pointed_at(&look_now)))
                                .cursor_pointer()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(colours.text.0))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.exit_preview(window, cx);
                                }))
                                .child("Back to latest"),
                        )
                        .child(
                            div()
                                .id("artifact-preview-restore")
                                .named(format!("Restore v{ver_num}…"))
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(button_ground(&look_now))
                                .hover(move |s| s.bg(button_pointed_at(&look_now)))
                                .cursor_pointer()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(colours.text.0))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ask_restore(version.clone(), cx);
                                }))
                                .child(format!("Restore v{ver_num}…")),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_error_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.preview.is_some() || self.deleted {
            return None;
        }
        let diagnostics = self.diagnostics_for_latest(cx);
        if diagnostics.is_empty() {
            return None;
        }
        let look_now = look(cx);
        let colours = look_now.its.colours;
        let latest_diag = &diagnostics[0];
        let summary_text = if diagnostics.len() > 1 {
            format!("{} (+{} more)", latest_diag.message, diagnostics.len() - 1)
        } else {
            latest_diag.message.clone()
        };
        let fix_diags = diagnostics.clone();
        let details_open = self.error_details_open;
        let details_panel = details_open.then(|| {
            div()
                .w_full()
                .px(px(14.))
                .pb(px(10.))
                .pt(px(2.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(diagnostics.iter().take(10).map(|d| {
                    let loc = match (d.source.as_deref(), d.line) {
                        (Some(src), Some(line)) if !src.is_empty() => format!("{src}:{line}"),
                        (Some(src), None) if !src.is_empty() => src.to_owned(),
                        (None, Some(line)) => format!("line {line}"),
                        _ => String::new(),
                    };
                    div()
                        .rounded(px(6.))
                        .bg(rgb(colours.ink.0))
                        .px(px(8.))
                        .py(px(5.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .font_family(MONO)
                                .text_size(px(11.))
                                .text_color(rgb(colours.text.0))
                                .child(d.message.clone()),
                        )
                        .when(!loc.is_empty(), |el| {
                            el.child(
                                div()
                                    .font_family(MONO)
                                    .text_size(px(10.5))
                                    .text_color(rgb(colours.quiet.0))
                                    .child(loc),
                            )
                        })
                }))
        });
        Some(
            div()
                .w_full()
                .bg(rgb(colours.raise.0))
                .border_b_1()
                .border_color(look_now.line)
                .flex()
                .flex_col()
                .child(
                    div()
                        .w_full()
                        .px(px(14.))
                        .py(px(7.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(ui::dot(look_now.failed).size(px(7.)).flex_none())
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(rgb(colours.text.0))
                                        .child(summary_text),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .id("artifact-error-details")
                                        .named("Details")
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(6.))
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(rgb(colours.raise_2.0)))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_size(px(12.))
                                        .text_color(rgb(colours.quiet.0))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.error_details_open = !this.error_details_open;
                                            cx.notify();
                                        }))
                                        .child("Details")
                                        .child(
                                            ui::icon(if details_open {
                                                "chevron-down"
                                            } else {
                                                "chevron-right"
                                            })
                                            .size(px(12.))
                                            .text_color(rgb(colours.quiet.0)),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("artifact-error-fix")
                                        .named("Fix")
                                        .px(px(10.))
                                        .py(px(3.))
                                        .rounded(px(6.))
                                        .bg(button_ground(&look_now))
                                        .hover(move |s| s.bg(button_pointed_at(&look_now)))
                                        .cursor_pointer()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(colours.text.0))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let summary = this.summary(cx);
                                            let name = summary
                                                .as_ref()
                                                .map(|s| s.name.as_str())
                                                .unwrap_or("Artifact");
                                            let version = summary
                                                .as_ref()
                                                .map(|s| s.latest_version)
                                                .or(this.loaded_version)
                                                .unwrap_or(1);
                                            let text = format_diagnostics_prompt(
                                                name, version, &fix_diags,
                                            );
                                            this.open_ask_prompt(
                                                "Fix artifact".to_owned(),
                                                text,
                                                cx,
                                            );
                                        }))
                                        .child("Fix"),
                                ),
                        ),
                )
                .children(details_panel)
                .into_any_element(),
        )
    }

    fn render_history_drawer(&self, cx: &mut Context<Self>) -> AnyElement {
        let look_now = look(cx);
        let colours = look_now.its.colours;
        let latest = self.summary(cx).map(|s| s.latest_version).unwrap_or(0);
        let now = now_ms();
        let header = div()
            .w_full()
            .px(px(14.))
            .py(px(10.))
            .border_b_1()
            .border_color(look_now.line)
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(colours.text.0))
                    .child("Version history"),
            )
            .child(
                div()
                    .id("artifact-history-close")
                    .named("Close version history")
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(colours.raise_2.0)))
                    .text_size(px(12.))
                    .text_color(rgb(colours.quiet.0))
                    .on_click(cx.listener(|this, _, _, cx| this.close_history(cx)))
                    .child("Close"),
            );
        let body: AnyElement = if self.versions_loading && self.versions.is_empty() {
            div()
                .p(px(24.))
                .child(ui::quiet("Loading versions…", cx))
                .into_any_element()
        } else if let Some(err) = &self.versions_error {
            div()
                .p(px(24.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(ui::quiet(err.clone(), cx))
                .child(
                    div()
                        .id("artifact-history-retry")
                        .px(px(10.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .bg(button_ground(&look_now))
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(rgb(colours.text.0))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.fetch_versions(window, cx);
                        }))
                        .child("Retry"),
                )
                .into_any_element()
        } else if self.versions.is_empty() {
            div()
                .p(px(24.))
                .child(ui::quiet("No versions recorded yet.", cx))
                .into_any_element()
        } else {
            let rows = self.versions.iter().map(|ver| {
                let is_current = ver.version == latest;
                let is_previewing = self
                    .preview
                    .as_ref()
                    .is_some_and(|p| p.version.version == ver.version);
                let is_loading_this = self.preview_loading == Some(ver.version);
                let when = formatting::ago(ver.created_at_ms, now);
                let mut meta = vec![format!("schema v{}", ver.state_schema_version)];
                if ver.state_checkpoint_hash.is_some() {
                    meta.push("saved data checkpoint".to_owned());
                }
                if !when.is_empty() {
                    meta.push(when);
                }
                let ver_num = ver.version;
                let restore_ver = ver.clone();
                div()
                    .w_full()
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(8.))
                    .bg(rgb(colours.raise.0))
                    .border_1()
                    .border_color(look_now.line)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(colours.text.0))
                                            .child(format!("v{ver_num}")),
                                    )
                                    .when(is_current, |row| {
                                        row.child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(999.))
                                                .bg(rgb(colours.raise_2.0))
                                                .text_size(px(10.5))
                                                .text_color(rgb(colours.quiet.0))
                                                .child("Current"),
                                        )
                                    })
                                    .when(is_previewing, |row| {
                                        row.child(
                                            div()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(999.))
                                                .bg(rgb(colours.raise_2.0))
                                                .text_size(px(10.5))
                                                .text_color(rgb(colours.text.0))
                                                .child("Previewing"),
                                        )
                                    }),
                            )
                            .when_some(
                                ver.note.as_deref().filter(|n| !n.is_empty()),
                                |col, note| {
                                    col.child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(colours.text.0))
                                            .child(note.to_owned()),
                                    )
                                },
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(colours.quiet.0))
                                    .child(meta.join(" · ")),
                            ),
                    )
                    .when(!is_current, |row| {
                        row.child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .id(("artifact-ver-preview", ver_num as usize))
                                        .named(format!("Preview v{ver_num}"))
                                        .px(px(9.))
                                        .py(px(4.))
                                        .rounded(px(6.))
                                        .bg(button_ground(&look_now))
                                        .hover(move |s| s.bg(button_pointed_at(&look_now)))
                                        .cursor_pointer()
                                        .text_size(px(12.))
                                        .text_color(rgb(colours.text.0))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.start_preview(ver_num, window, cx);
                                        }))
                                        .child(if is_loading_this {
                                            "Loading…"
                                        } else {
                                            "Preview"
                                        }),
                                )
                                .child(
                                    div()
                                        .id(("artifact-ver-restore", ver_num as usize))
                                        .named(format!("Restore v{ver_num}…"))
                                        .px(px(9.))
                                        .py(px(4.))
                                        .rounded(px(6.))
                                        .bg(button_ground(&look_now))
                                        .hover(move |s| s.bg(button_pointed_at(&look_now)))
                                        .cursor_pointer()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(colours.text.0))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ask_restore(restore_ver.clone(), cx);
                                        }))
                                        .child("Restore…"),
                                ),
                        )
                    })
            });
            ui::vertical_scroll(
                "artifact-history-list",
                &self.history_scroll,
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(14.))
                    .children(rows),
            )
            .flex_1()
            .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(colours.ink.0))
            .child(header)
            .child(body)
            .into_any_element()
    }

    fn render_source_drawer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let look_now = look(cx);
        let colours = look_now.its.colours;
        let files: BTreeMap<String, Vec<u8>> = if let Some(preview) = &self.preview {
            preview.files.clone()
        } else if let Some(gateway) = self.gateway_id(cx) {
            self.hub
                .update(cx, |hub, _| {
                    hub.board
                        .artifacts_mut()
                        .bundle_files(gateway, self.artifact)
                })
                .unwrap_or_default()
        } else {
            BTreeMap::new()
        };
        let file_names: Vec<String> = files.keys().cloned().collect();
        let active_name = self
            .source_file
            .as_ref()
            .filter(|name| files.contains_key(*name))
            .cloned()
            .or_else(|| {
                files
                    .contains_key(meh_proto::artifact::INDEX_HTML)
                    .then(|| meh_proto::artifact::INDEX_HTML.to_owned())
            })
            .or_else(|| file_names.first().cloned());
        let active_text = active_name
            .as_deref()
            .and_then(|name| files.get(name))
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .unwrap_or_default();
        let copy_text = active_text.clone();
        let copy_name = active_name.clone().unwrap_or_else(|| "source".to_owned());
        let header = div()
            .w_full()
            .px(px(14.))
            .py(px(10.))
            .border_b_1()
            .border_color(look_now.line)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(colours.text.0))
                    .child(if let Some(p) = &self.preview {
                        format!("Source · v{} (read-only)", p.version.version)
                    } else {
                        "Source".to_owned()
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(!active_text.is_empty(), |row| {
                        row.child(
                            div()
                                .id("artifact-source-copy")
                                .named("Copy source")
                                .px(px(9.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(button_ground(&look_now))
                                .hover(move |s| s.bg(button_pointed_at(&look_now)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .text_size(px(12.))
                                .text_color(rgb(colours.text.0))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(CardEvent::Copy(copy_text.clone()));
                                    cx.emit(CardEvent::Done(format!("Copied {copy_name}")));
                                }))
                                .child(
                                    ui::icon("copy")
                                        .size(px(12.))
                                        .text_color(rgb(colours.quiet.0)),
                                )
                                .child("Copy"),
                        )
                    })
                    .child(
                        div()
                            .id("artifact-source-close")
                            .named("Close source")
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(colours.raise_2.0)))
                            .text_size(px(12.))
                            .text_color(rgb(colours.quiet.0))
                            .on_click(cx.listener(|this, _, _, cx| this.close_source(cx)))
                            .child("Close"),
                    ),
            );
        let tabs = (file_names.len() > 1).then(|| {
            div()
                .w_full()
                .px(px(14.))
                .py(px(6.))
                .border_b_1()
                .border_color(look_now.line)
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(file_names.iter().enumerate().map(|(idx, name)| {
                    let selected = active_name.as_deref() == Some(name.as_str());
                    let pick = name.clone();
                    div()
                        .id(("artifact-source-tab", idx))
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .when(selected, |el| el.bg(rgb(colours.raise_2.0)))
                        .text_size(px(12.))
                        .font_family(MONO)
                        .text_color(if selected {
                            rgb(colours.text.0)
                        } else {
                            rgb(colours.quiet.0)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.source_file = Some(pick.clone());
                            cx.notify();
                        }))
                        .child(name.clone())
                }))
        });
        let code_body = ui::vertical_scroll(
            "artifact-source-body",
            &self.source_scroll,
            div()
                .p(px(14.))
                .font_family(MONO)
                .text_size(px(12.))
                .text_color(rgb(colours.text.0))
                .child(if active_text.is_empty() {
                    "No source files loaded.".to_owned()
                } else {
                    active_text
                }),
        )
        .flex_1();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(colours.ink.0))
            .child(header)
            .children(tabs)
            .child(code_body)
            .into_any_element()
    }

    fn render_inspect_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look_now = look(cx);
        let colours = look_now.its.colours;
        if let Some(active) = &self.active_eval {
            let label = match active.agent_name.as_deref().filter(|s| !s.is_empty()) {
                Some(name) => format!("{name} inspecting"),
                None => "Agent inspecting".to_owned(),
            };
            return Some(
                div()
                    .w_full()
                    .px(px(14.))
                    .py(px(6.))
                    .bg(rgb(colours.raise.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().size(px(6.)).rounded(px(999.)).bg(rgb(colours.ring.0)))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(colours.text.0))
                                    .child(label),
                            ),
                    )
                    .child(
                        div()
                            .id("artifact-stop-inspection")
                            .named("Stop inspection")
                            .px(px(10.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(button_ground(&look_now))
                            .hover(move |s| s.bg(button_pointed_at(&look_now)))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(colours.text.0))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.stop_inspection(window, cx);
                            }))
                            .child("Stop"),
                    )
                    .into_any_element(),
            );
        }
        if !self.eval_allowed {
            return Some(
                div()
                    .w_full()
                    .px(px(14.))
                    .py(px(6.))
                    .bg(rgb(colours.raise.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(colours.quiet.0))
                            .child("Inspection paused"),
                    )
                    .child(
                        div()
                            .id("artifact-resume-inspection")
                            .named("Resume inspection")
                            .px(px(10.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(button_ground(&look_now))
                            .hover(move |s| s.bg(button_pointed_at(&look_now)))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(colours.text.0))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.resume_inspection(cx);
                            }))
                            .child("Resume"),
                    )
                    .into_any_element(),
            );
        }
        None
    }

    fn render_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = look(cx);
        let colours = look.its.colours;
        let summary = self.summary(cx);
        if summary.as_ref().is_some_and(|s| s.archived_at_ms.is_some()) {
            return Some(
                div()
                    .w_full()
                    .px(px(14.))
                    .py(px(8.))
                    .bg(rgb(colours.raise.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(colours.quiet.0))
                            .child("Archived artifact"),
                    )
                    .child(
                        div()
                            .id("artifact-restore-archived")
                            .named("Restore artifact")
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .bg(button_ground(&look))
                            .hover(move |s| s.bg(button_pointed_at(&look)))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(colours.text.0))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.run_manage(ManageArtifactAction::RestoreArchived, window, cx);
                            }))
                            .child("Restore"),
                    )
                    .into_any_element(),
            );
        }
        let gateway = self.gateway_id(cx)?;
        let conflict = self
            .hub
            .read(cx)
            .board
            .artifacts()
            .entry(gateway, self.artifact)
            .and_then(|e| e.conflict())?;
        let label = if conflict.schema_mismatch {
            "Updated to a newer structure"
        } else {
            "Updated elsewhere"
        };
        Some(
            div()
                .w_full()
                .px(px(14.))
                .py(px(8.))
                .bg(rgb(colours.raise.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(colours.text.0))
                        .child(label),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("artifact-conflict-use-latest")
                                .named("Use latest")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .bg(button_ground(&look))
                                .hover(move |s| s.bg(button_pointed_at(&look)))
                                .cursor_pointer()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(colours.text.0))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.resolve_use_latest(cx);
                                }))
                                .child("Use latest"),
                        )
                        .when(!conflict.schema_mismatch, |row| {
                            row.child(
                                div()
                                    .id("artifact-conflict-retry-mine")
                                    .named("Retry mine")
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .bg(button_ground(&look))
                                    .hover(move |s| s.bg(button_pointed_at(&look)))
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(colours.text.0))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.resolve_retry_mine(cx);
                                    }))
                                    .child("Retry mine"),
                            )
                        }),
                )
                .into_any_element(),
        )
    }

    fn render_body(
        &mut self,
        ctx: &RenderCardCtx<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.is_shown {
            self.sync_theme(cx);
        }
        let look = look(cx);
        let colours = look.its.colours;
        if self.deleted {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.))
                .child(ui::quiet("This artifact was deleted", cx))
                .into_any_element();
        }
        let tab_menu = if ctx.in_tab && self.thread.is_some() {
            self.menu_button(ctx, cx).map(|btn| {
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(4.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(btn)
                    .into_any_element()
            })
        } else {
            None
        };
        if self.history_open {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .children(tab_menu)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(self.render_history_drawer(cx)),
                )
                .into_any_element();
        }
        if self.source_open {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .children(tab_menu)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(self.render_source_drawer(cx)),
                )
                .into_any_element();
        }
        if self.ext_drawer.is_some() {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .children(tab_menu)
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(self.render_extension_drawer(ctx, window, cx)),
                )
                .into_any_element();
        }
        if let Some(problem) = self
            .error
            .clone()
            .or_else(|| self.view.read(cx).problem(cx))
        {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .children(tab_menu)
                .child(
                    div()
                        .flex_1()
                        .size_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(12.))
                        .p(px(24.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(colours.quiet.0))
                                .child(problem),
                        )
                        .child(
                            div()
                                .id("artifact-retry-load")
                                .named("Retry")
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .bg(button_ground(&look))
                                .hover(move |s| s.bg(button_pointed_at(&look)))
                                .cursor_pointer()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(colours.text.0))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.error = None;
                                    this.view.update(cx, |v, cx| v.reload(cx));
                                    this.fetch(window, cx);
                                }))
                                .child("Retry"),
                        ),
                )
                .into_any_element();
        }
        let preview_banner = self.render_preview_banner(cx);
        let error_bar = self.render_error_bar(cx);
        let inspect_banner = self.render_inspect_banner(cx);
        let banner = self.render_banner(cx);
        let web = self.view.read(cx).render();
        let loading = self.loading && !self.view.read(cx).is_visible(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(tab_menu)
            .children(preview_banner)
            .children(error_bar)
            .children(inspect_banner)
            .children(banner)
            .child(
                div()
                    .flex_1()
                    .size_full()
                    .relative()
                    .child(web)
                    .when(loading, |el| {
                        el.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(ui::quiet("Loading artifact...", cx)),
                        )
                    }),
            )
            .into_any_element()
    }
}

pub(crate) struct ArtifactCard {
    entity: Entity<ArtifactCardView>,
    _watching: [Subscription; 2],
}

impl ArtifactCard {
    pub(crate) fn open(
        thread: ThreadId,
        artifact: ArtifactId,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let entity = cx.new(|cx| ArtifactCardView::new(Some(thread), artifact, args, window, cx));
        let watching = watch(&entity, window, cx);
        Self {
            entity,
            _watching: watching,
        }
    }

    pub(crate) fn open_standalone(
        artifact: ArtifactId,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let entity = cx.new(|cx| ArtifactCardView::new(None, artifact, args, window, cx));
        let watching = watch(&entity, window, cx);
        Self {
            entity,
            _watching: watching,
        }
    }
}

impl OpenCard for ArtifactCard {
    fn shown(&mut self, window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, cx| view.shown(window, cx));
    }

    fn hidden(&mut self, _window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, cx| view.hidden(cx));
    }

    fn set_in_tab(&mut self, in_tab: bool, cx: &mut App) {
        self.entity.update(cx, |view, cx| {
            view.in_tab = in_tab;
            view.view.update(cx, |v, cx| v.set_on_panel(!in_tab, cx));
            view.sync_theme(cx);
        });
    }

    fn set_covered(&mut self, is_covered: bool, cx: &mut App) {
        self.entity.update(cx, |view, cx| {
            view.shell_covered = is_covered;
            view.sync_covered(cx);
        });
    }

    fn render(&mut self, ctx: &RenderCardCtx<'_>, window: &mut Window, cx: &mut App) -> AnyElement {
        self.entity
            .update(cx, |view, cx| view.render_body(ctx, window, cx))
    }

    fn header_action(&self, ctx: &RenderCardCtx<'_>, cx: &mut App) -> Option<AnyElement> {
        self.entity.update(cx, |view, cx| view.menu_button(ctx, cx))
    }

    fn surface(&self, cx: &App) -> Option<WebSurface> {
        let view = self.entity.read(cx);
        let art = view.view.read(cx);
        let (web, bounds) = art.webs(cx)?;
        let names = art.names(cx).map(|(names, _, label)| (names, label));
        Some(WebSurface { web, bounds, names })
    }

    fn reconnected(&mut self, window: &mut Window, cx: &mut App) {
        self.entity
            .update(cx, |view, cx| view.reconnected(window, cx));
    }

    fn ambient_reply(&self, cx: &App) -> Option<meh_proto::event::ReplyTo> {
        let view = self.entity.read(cx);
        if view.deleted {
            return None;
        }
        let name = view
            .summary(cx)
            .map(|s| s.name)
            .unwrap_or_else(|| "Artifact".to_owned());
        Some(meh_proto::event::ReplyTo::open_artifact(
            view.artifact,
            name,
        ))
    }

    #[cfg(test)]
    fn shows_header_ask_for_test(&self, in_tab: bool, cx: &App) -> bool {
        self.entity.read(cx).shows_header_ask(in_tab, cx)
    }

    #[cfg(test)]
    fn trigger_header_ask_for_test(&self, in_tab: bool, cx: &mut App) -> bool {
        self.entity
            .update(cx, |view, cx| view.trigger_header_ask(in_tab, cx))
    }
}

#[cfg(test)]
mod tests {
    use crate::ui;

    #[test]
    fn artifact_ui_icons_all_exist_in_bundle() {
        for name in [
            "ellipsis",
            "rotate-ccw-clock",
            "bookmark",
            "pin",
            "pin-off",
            "refresh-cw",
            "eye",
            "eye-off",
            "archive",
            "undo-2",
            "layout-grid",
            "code",
            "download",
            "globe",
            "trash",
            "message-square",
            "copy",
            "chevron-down",
            "chevron-right",
            "arrow-up-right",
            "maximize-2",
            "minimize-2",
        ] {
            assert!(ui::has_icon(name), "missing bundled icon '{name}'");
        }
    }
}
